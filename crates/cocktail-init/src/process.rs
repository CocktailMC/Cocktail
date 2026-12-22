use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use chrono::Utc;
use sysinfo::{Pid, ProcessesToUpdate, System};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::{Child, Command};
use tokio::sync::{Mutex, broadcast, mpsc};
use tracing::{error, info, warn};

use crate::util::{self, ParsedGameStats};

use cocktail_shared::model::{InstanceEvent, InstanceStatus, LogLine, MetricSample};

pub use cocktail_shared::runtime::StopMode;

#[derive(Debug, Default, Clone)]
struct LiveStats {
    game: ParsedGameStats,
    ready: bool,
}

#[derive(Debug, Clone)]
pub struct ProcessHandle {
    pub child_id: u32,
    pub reattached: bool,
    stop_tx: mpsc::Sender<StopMode>,
    cmd_tx: mpsc::Sender<String>,

    pub container_name: Option<String>,
    pub(crate) container_id: Option<String>,
}

impl ProcessHandle {
    #[cfg(test)]
    pub(crate) fn intercept_stops(&mut self) -> (mpsc::Receiver<StopMode>, Self) {
        let original = self.clone();
        let (tx, rx) = mpsc::channel(1);
        self.stop_tx = tx;
        (rx, original)
    }

    pub async fn stop(self, mode: StopMode) {
        let _ = tokio::time::timeout(Duration::from_secs(5), self.stop_tx.send(mode)).await;
    }

    pub async fn send_command(&self, command: String) -> anyhow::Result<()> {
        self.cmd_tx
            .send(command)
            .await
            .map_err(|_| anyhow::anyhow!("process is not accepting commands"))
    }
}

pub async fn spawn_instance(
    instance_id: String,
    workdir: String,
    command: Option<String>,
    mut args: Vec<String>,
    memory_mib: u32,
    port: u16,
    events: broadcast::Sender<InstanceEvent>,
) -> anyhow::Result<ProcessHandle> {
    std::fs::create_dir_all(&workdir)?;

    if command.is_none() {
        return spawn_demo(instance_id, events).await;
    }

    let bin = command.as_ref().unwrap();
    if util::is_java_command(bin) {
        util::inject_jvm_memory(&mut args, memory_mib);
    }

    let child = build_command(bin, &args, &workdir, &instance_id)?;
    attach_child(instance_id, child, events, None, Some(workdir), false, port).await
}

pub async fn spawn_external_command(
    instance_id: String,
    bin: String,
    args: Vec<String>,
    events: broadcast::Sender<InstanceEvent>,
    container_name: Option<String>,
) -> anyhow::Result<ProcessHandle> {
    use std::process::Stdio;
    let mut cmd = Command::new(&bin);
    cmd.args(&args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(false);
    crate::wincompat::hide_console(&mut cmd);
    let child = cmd.spawn()?;
    attach_child(instance_id, child, events, container_name, None, false, 0).await
}

async fn attach_child(
    instance_id: String,
    mut child: Child,
    events: broadcast::Sender<InstanceEvent>,
    container_name: Option<String>,
    workdir: Option<String>,
    reattached: bool,
    port: u16,
) -> anyhow::Result<ProcessHandle> {
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let stdin = child.stdin.take();
    let child_id = child.id().unwrap_or(0);

    let (stop_tx, stop_rx) = mpsc::channel::<StopMode>(1);
    let (stop_metrics_tx, stop_metrics_rx) = mpsc::channel::<()>(1);
    let (cmd_tx, mut cmd_rx) = mpsc::channel::<String>(64);
    let live = Arc::new(Mutex::new(LiveStats {
        ready: reattached,
        ..Default::default()
    }));
    let (stop_logs_tx, stop_logs_rx) = mpsc::channel::<()>(1);

    if let Some(stdout) = stdout {
        tokio::spawn(pipe_lines(
            stdout,
            "stdout".into(),
            instance_id.clone(),
            events.clone(),
            Arc::clone(&live),
        ));
    }
    if let Some(stderr) = stderr {
        tokio::spawn(pipe_lines(
            stderr,
            "stderr".into(),
            instance_id.clone(),
            events.clone(),
            Arc::clone(&live),
        ));
    }

    let fifo_file = workdir
        .as_deref()
        .and_then(|dir| open_cmd_fifo(dir).ok())
        .map(|f| Arc::new(Mutex::new(f)));
    let docker_name = container_name.clone();
    let id_for_cmd = instance_id.clone();
    let events_for_cmd = events.clone();
    let stdin_shared = stdin.map(|s| Arc::new(Mutex::new(s)));
    let stdin_for_cmd = stdin_shared.clone();
    let fifo_for_cmd = fifo_file.clone();
    tokio::spawn(async move {
        while let Some(cmd) = cmd_rx.recv().await {
            let _ = events_for_cmd.send(InstanceEvent::Log {
                instance_id: id_for_cmd.clone(),
                line: LogLine {
                    ts: Utc::now(),
                    stream: "stdin".into(),
                    line: format!("> {cmd}"),
                },
            });
            if let Some(name) = docker_name.as_ref() {
                let _ = docker_write_stdin(name, &cmd).await;
                continue;
            }
            if let Some(fifo) = fifo_for_cmd.as_ref() {
                let line = format!("{cmd}\n");
                let mut guard = fifo.lock().await;
                if std::io::Write::write_all(&mut *guard, line.as_bytes()).is_err() {
                    break;
                }
                let _ = std::io::Write::flush(&mut *guard);
                continue;
            }
            if let Some(stdin) = stdin_for_cmd.as_ref() {
                let line = format!("{cmd}\n");
                let mut guard = stdin.lock().await;
                if guard.write_all(line.as_bytes()).await.is_err() {
                    break;
                }
                let _ = guard.flush().await;
            }
        }
    });

    tokio::spawn(follow_file(
        console_log_path(&instance_id),
        true,
        "stdout".into(),
        instance_id.clone(),
        events.clone(),
        Arc::clone(&live),
        stop_logs_rx,
    ));

    tokio::spawn(supervise(
        child,
        stop_rx,
        stdin_shared,
        fifo_file,
        container_name.clone(),
        stop_metrics_tx,
        stop_logs_tx,
        instance_id.clone(),
        events.clone(),
        child_id,
        reattached,
    ));
    tokio::spawn(metric_ticker(
        instance_id.clone(),
        child_id,
        port,
        container_name.is_some(),
        events,
        stop_metrics_rx,
        live,
        Some(cmd_tx.clone()),
    ));

    info!(pid = child_id, reattached, "instance process spawned");
    Ok(ProcessHandle {
        child_id,
        reattached,
        stop_tx,
        cmd_tx,
        container_name,
        container_id: None,
    })
}

async fn spawn_demo(
    instance_id: String,
    events: broadcast::Sender<InstanceEvent>,
) -> anyhow::Result<ProcessHandle> {
    let (stop_tx, mut stop_rx) = mpsc::channel::<StopMode>(1);
    let (stop_metrics_tx, stop_metrics_rx) = mpsc::channel::<()>(1);
    let (cmd_tx, mut cmd_rx) = mpsc::channel::<String>(64);
    let live = Arc::new(Mutex::new(LiveStats::default()));

    let events_run = events.clone();
    let id_run = instance_id.clone();
    let live_demo = Arc::clone(&live);
    tokio::spawn(async move {
        let _ = events_run.send(InstanceEvent::StatusChanged {
            instance_id: id_run.clone(),
            status: InstanceStatus::Running,
            at: Utc::now(),
        });
        let _ = events_run.send(InstanceEvent::Log {
            instance_id: id_run.clone(),
            line: LogLine {
                ts: Utc::now(),
                stream: "stdout".into(),
                line: format!("[Demo] Cocktail instance {id_run} starting"),
            },
        });

        let mut tick = 0u32;
        let mut players = 0u32;
        let mut interval = tokio::time::interval(Duration::from_secs(2));
        loop {
            tokio::select! {
                Some(mode) = stop_rx.recv() => {
                    if matches!(mode, StopMode::Graceful) {
                        let _ = events_run.send(InstanceEvent::Log {
                            instance_id: id_run.clone(),
                            line: LogLine {
                                ts: Utc::now(),
                                stream: "stdout".into(),
                                line: "[Demo] Stopping the server".into(),
                            },
                        });
                        tokio::time::sleep(Duration::from_millis(200)).await;
                    }
                    let _ = stop_metrics_tx.send(()).await;
                    let _ = events_run.send(InstanceEvent::StatusChanged {
                        instance_id: id_run,
                        status: InstanceStatus::Stopped,
                        at: Utc::now(),
                    });
                    break;
                }
                Some(cmd) = cmd_rx.recv() => {
                    let _ = events_run.send(InstanceEvent::Log {
                        instance_id: id_run.clone(),
                        line: LogLine {
                            ts: Utc::now(),
                            stream: "stdin".into(),
                            line: format!("> {cmd}"),
                        },
                    });
                    let lower = cmd.to_ascii_lowercase();
                    if lower == "list" || lower.starts_with("list ") {
                        players = 2;
                        let line = format!("There are {players} of a max of 20 players online: Steve, Alex");
                        {
                            let mut g = live_demo.lock().await;
                            g.game.players = Some(players);
                        }
                        let _ = events_run.send(InstanceEvent::Log {
                            instance_id: id_run.clone(),
                            line: LogLine {
                                ts: Utc::now(),
                                stream: "stdout".into(),
                                line,
                            },
                        });
                    } else {
                        let _ = events_run.send(InstanceEvent::Log {
                            instance_id: id_run.clone(),
                            line: LogLine {
                                ts: Utc::now(),
                                stream: "stdout".into(),
                                line: format!("[Demo] executed: {cmd}"),
                            },
                        });
                    }
                }
                _ = interval.tick() => {
                    tick = tick.wrapping_add(1);
                    let tps = 20.0_f32;
                    {
                        let mut g = live_demo.lock().await;
                        g.game.tps = Some(tps);
                        g.game.mspt = Some(4.0);
                        g.game.players = Some(players);
                        g.game.entities = Some(120);
                        g.game.chunks = Some(50);
                        g.game.heap_used_mib = Some(256.0);
                        g.game.heap_max_mib = Some(1024.0);
                    }
                    let line = format!(
                        "[{}] [Server thread/INFO]: TPS={tps:.1} MSPT=4.0 players={players} entities=120 chunks=50 Heap: 256M / 1024M",
                        Utc::now().to_rfc3339()
                    );
                    let _ = events_run.send(InstanceEvent::Log {
                        instance_id: id_run.clone(),
                        line: LogLine {
                            ts: Utc::now(),
                            stream: "stdout".into(),
                            line,
                        },
                    });
                }
            }
        }
    });

    tokio::spawn(metric_ticker(
        instance_id,
        0,
        25565,
        false,
        events,
        stop_metrics_rx,
        live,
        Some(cmd_tx.clone()),
    ));
    Ok(ProcessHandle {
        child_id: 0,
        reattached: false,
        stop_tx,
        cmd_tx,
        container_name: None,
        container_id: None,
    })
}

fn wrap_script_command(bin: &str, args: &[String]) -> (String, Vec<String>) {
    let lower = Path::new(bin)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(bin)
        .to_ascii_lowercase();
    if lower.ends_with(".bat") || lower.ends_with(".cmd") {
        let mut all = vec!["/C".into(), bin.to_string()];
        all.extend(args.iter().cloned());
        return ("cmd.exe".into(), all);
    }
    if lower.ends_with(".sh") || lower.ends_with(".command") {
        let mut all = vec![bin.to_string()];
        all.extend(args.iter().cloned());
        return ("sh".into(), all);
    }
    (bin.to_string(), args.to_vec())
}

fn build_command(
    bin: &str,
    args: &[String],
    workdir: &str,
    instance_id: &str,
) -> anyhow::Result<Child> {
    use std::process::Stdio;

    let log = open_console_log(instance_id)?;
    let err = log.try_clone()?;
    let (bin, args) = wrap_script_command(bin, args);
    let mut cmd = Command::new(&bin);
    cmd.args(&args)
        .current_dir(workdir)
        .stdout(Stdio::from(log))
        .stderr(Stdio::from(err))
        .kill_on_drop(false);
    crate::java::apply_isolated_env(&mut cmd, &bin, workdir);
    crate::wincompat::hide_console(&mut cmd);

    #[cfg(unix)]
    {
        ensure_fifo(&fifo_path(workdir))?;
        let fifo = open_cmd_fifo(workdir)?;
        cmd.stdin(Stdio::from(fifo));
    }
    #[cfg(windows)]
    {
        let bridge_out = crate::stdin_bridge::spawn_bridge(workdir)?;
        cmd.stdin(Stdio::from(bridge_out));
    }
    #[cfg(not(any(unix, windows)))]
    {
        cmd.stdin(Stdio::piped());
    }

    Ok(cmd.spawn()?)
}

const MAX_LOG_LINE: usize = 64 * 1024;

#[derive(Default)]
struct LogBuffer {
    bytes: Vec<u8>,
    truncated: bool,
}

impl LogBuffer {
    fn append(&mut self, part: &[u8]) {
        let count = part.len().min(MAX_LOG_LINE - self.bytes.len());
        self.bytes.extend_from_slice(&part[..count]);
        self.truncated |= count < part.len();
    }

    fn finish(&mut self) -> String {
        let bytes = self.bytes.strip_suffix(b"\r").unwrap_or(&self.bytes);
        let mut line = String::from_utf8_lossy(bytes).into_owned();
        if self.truncated {
            line.push_str(" [truncated]");
        }
        self.bytes.clear();
        self.truncated = false;
        line
    }

    async fn consume(
        &mut self,
        input: &[u8],
        stream: &str,
        instance_id: &str,
        events: &broadcast::Sender<InstanceEvent>,
        live: &Mutex<LiveStats>,
        skip_empty: bool,
    ) {
        for part in input.split_inclusive(|byte| *byte == b'\n') {
            let Some(content) = part.strip_suffix(b"\n") else {
                self.append(part);
                continue;
            };
            self.append(content);
            let line = self.finish();
            if skip_empty && line.is_empty() {
                continue;
            }
            let parsed = util::parse_game_stats(&line);
            {
                let mut g = live.lock().await;
                util::merge_game_stats(&mut g.game, &parsed);
                if util::minecraft_ready(&line) {
                    g.ready = true;
                }
            }
            let _ = events.send(InstanceEvent::Log {
                instance_id: instance_id.to_owned(),
                line: LogLine {
                    ts: Utc::now(),
                    stream: stream.to_owned(),
                    line,
                },
            });
        }
    }
}

async fn pipe_lines<R>(
    mut reader: R,
    stream: String,
    instance_id: String,
    events: broadcast::Sender<InstanceEvent>,
    live: Arc<Mutex<LiveStats>>,
) where
    R: tokio::io::AsyncRead + Unpin,
{
    let mut buffer = LogBuffer::default();
    let mut chunk = [0; 8192];
    while let Ok(n) = reader.read(&mut chunk).await {
        if n == 0 {
            if !buffer.bytes.is_empty() {
                buffer
                    .consume(b"\n", &stream, &instance_id, &events, &live, false)
                    .await;
            }
            break;
        }
        buffer
            .consume(&chunk[..n], &stream, &instance_id, &events, &live, false)
            .await;
    }
}

async fn supervise(
    mut child: Child,
    mut stop_rx: mpsc::Receiver<StopMode>,
    stdin: Option<Arc<Mutex<tokio::process::ChildStdin>>>,
    fifo: Option<Arc<Mutex<std::fs::File>>>,
    container_name: Option<String>,
    stop_metrics_tx: mpsc::Sender<()>,
    stop_logs_tx: mpsc::Sender<()>,
    instance_id: String,
    events: broadcast::Sender<InstanceEvent>,
    child_id: u32,
    reattached: bool,
) {
    let _ = events.send(InstanceEvent::StatusChanged {
        instance_id: instance_id.clone(),
        status: InstanceStatus::Running,
        at: Utc::now(),
    });
    if reattached {
        let _ = events.send(InstanceEvent::Log {
            instance_id: instance_id.clone(),
            line: LogLine {
                ts: Utc::now(),
                stream: "system".into(),
                line: format!("已接管仍在运行的进程 pid={child_id}"),
            },
        });
    }

    tokio::select! {
        Some(mode) = stop_rx.recv() => {
            match mode {
                StopMode::Graceful => {
                    request_graceful_stop(stdin.as_ref(), fifo.as_ref(), container_name.as_deref()).await;
                    let _ = events.send(InstanceEvent::Log {
                        instance_id: instance_id.clone(),
                        line: LogLine {
                            ts: Utc::now(),
                            stream: "system".into(),
                            line: "graceful stop requested (stop)".into(),
                        },
                    });
                    match tokio::time::timeout(Duration::from_secs(30), child.wait()).await {
                        Ok(_) => {}
                        Err(_) => {
                            warn!(%instance_id, "graceful stop timed out; force killing");
                            let _ = events.send(InstanceEvent::Log {
                                instance_id: instance_id.clone(),
                                line: LogLine {
                                    ts: Utc::now(),
                                    stream: "system".into(),
                                    line: "优雅停止超时（30s），已强制停止进程".into(),
                                },
                            });
                            force_kill(child_id, container_name.as_deref()).await;
                            let _ = child.start_kill();
                            let _ = child.wait().await;
                        }
                    }
                }
                StopMode::Force => {
                    force_kill(child_id, container_name.as_deref()).await;
                    if let Err(e) = child.kill().await {
                        warn!(error = %e, "failed to kill child");
                    }
                    let _ = child.wait().await;
                }
            }
            if let Some(name) = container_name.as_deref() {
                docker_forget_stdin_attach(name).await;
            }
            let _ = stop_metrics_tx.send(()).await;
            let _ = stop_logs_tx.send(()).await;
            let _ = events.send(InstanceEvent::StatusChanged {
                instance_id,
                status: InstanceStatus::Stopped,
                at: Utc::now(),
            });
        }
        status = child.wait() => {
            let _ = stop_metrics_tx.send(()).await;
            let _ = stop_logs_tx.send(()).await;
            match status {
                Ok(s) if s.success() => {
                    let _ = events.send(InstanceEvent::StatusChanged {
                        instance_id,
                        status: InstanceStatus::Stopped,
                        at: Utc::now(),
                    });
                }
                Ok(_) | Err(_) => {
                    error!(%instance_id, "instance process exited abnormally");
                    let _ = events.send(InstanceEvent::StatusChanged {
                        instance_id,
                        status: InstanceStatus::Crashed,
                        at: Utc::now(),
                    });
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub async fn adopt_running(
    instance_id: String,
    pid: u32,
    expected_start: Option<u64>,
    workdir: String,
    events: broadcast::Sender<InstanceEvent>,
    container: Option<(String, String, Arc<super::runtime::ContainerRuntime>)>,
    reattached: bool,
    port: u16,
) -> anyhow::Result<ProcessHandle> {
    // Keep the name for the public handle, but pin all engine operations to the
    // original ID so a replacement with the same name cannot receive commands.
    let container_name = container.as_ref().map(|(name, _, _)| name.clone());
    let container = container.map(|(_, id, rt)| (id, rt));
    let container_id = container.as_ref().map(|(id, _)| id.clone());
    let (pid, adopted_start) = if container.is_some() {
        (0, None)
    } else {
        let (start, cwd) =
            process_snapshot(pid).ok_or_else(|| anyhow::anyhow!("process {pid} is not running"))?;
        anyhow::ensure!(
            snapshot_matches(start, cwd, expected_start, &workdir),
            "process identity changed"
        );
        (pid, Some(start))
    };

    // 容器实例 spawn / adopt 两条路径都会经过这里：预建立 stdin attach，
    // 让控制台命令与优雅停止直接复用命令通道（失败不致命，写入时会重试）。
    if let Some((name, rt)) = container.clone() {
        tokio::spawn(async move {
            if let Err(e) = rt.attach_stdin(&name).await {
                warn!(error = %e, name, "container stdin attach prewarm failed");
            }
        });
    }

    let (stop_tx, mut stop_rx) = mpsc::channel::<StopMode>(1);
    let (stop_metrics_tx, stop_metrics_rx) = mpsc::channel::<()>(1);
    let (cmd_tx, mut cmd_rx) = mpsc::channel::<String>(64);
    let live = Arc::new(Mutex::new(LiveStats {
        ready: reattached,
        ..Default::default()
    }));
    let (stop_logs_tx, stop_logs_rx) = mpsc::channel::<()>(1);

    let fifo_file = open_cmd_fifo(&workdir)
        .ok()
        .map(|f| Arc::new(Mutex::new(f)));
    let cmd_container = container.clone();
    let id_for_cmd = instance_id.clone();
    let events_for_cmd = events.clone();
    let fifo_for_cmd = fifo_file.clone();
    tokio::spawn(async move {
        while let Some(cmd) = cmd_rx.recv().await {
            let _ = events_for_cmd.send(InstanceEvent::Log {
                instance_id: id_for_cmd.clone(),
                line: LogLine {
                    ts: Utc::now(),
                    stream: "stdin".into(),
                    line: format!("> {cmd}"),
                },
            });
            if let Some((name, rt)) = &cmd_container {
                let _ = write_engine_stdin(rt, name, &cmd).await;
                continue;
            }
            if let Some(fifo) = fifo_for_cmd.as_ref() {
                let line = format!("{cmd}\n");
                let mut guard = fifo.lock().await;
                let _ = std::io::Write::write_all(&mut *guard, line.as_bytes());
                let _ = std::io::Write::flush(&mut *guard);
            }
        }
    });

    if let Some((name, rt)) = container.clone() {
        tokio::spawn(follow_docker_logs(
            rt,
            name,
            instance_id.clone(),
            events.clone(),
            Arc::clone(&live),
            stop_logs_rx,
        ));
    } else {
        tokio::spawn(follow_file(
            console_log_path(&instance_id),
            true,
            "stdout".into(),
            instance_id.clone(),
            events.clone(),
            Arc::clone(&live),
            stop_logs_rx,
        ));
    }
    let latest = std::path::PathBuf::from(&workdir)
        .join("logs")
        .join("latest.log");
    let (stop_latest_tx, stop_latest_rx) = mpsc::channel::<()>(1);
    tokio::spawn(follow_file(
        latest,
        true,
        "stdout".into(),
        instance_id.clone(),
        events.clone(),
        Arc::clone(&live),
        stop_latest_rx,
    ));

    let events_sup = events.clone();
    let id_sup = instance_id.clone();
    tokio::spawn(async move {
        let _ = events_sup.send(InstanceEvent::StatusChanged {
            instance_id: id_sup.clone(),
            status: InstanceStatus::Running,
            at: Utc::now(),
        });
        if reattached {
            let _ = events_sup.send(InstanceEvent::Log {
                instance_id: id_sup.clone(),
                line: LogLine {
                    ts: Utc::now(),
                    stream: "system".into(),
                    line: format!("已接管仍在运行的进程 pid={pid}"),
                },
            });
        }
        let mut requested = false;
        let still_owned =
            || process_snapshot(pid).is_some_and(|(start, _)| Some(start) == adopted_start);
        loop {
            tokio::select! {
                Some(mode) = stop_rx.recv() => {
                    requested = true;
                    if let Some((name, rt)) = &container {
                        if matches!(mode, StopMode::Graceful) {
                            match tokio::time::timeout(Duration::from_secs(32), rt.stop_instance(name)).await {
                                Ok(Ok(())) => {}
                                Ok(Err(e)) => {
                                    warn!(%name, error = %e, "could not confirm container stop");
                                    continue;
                                }
                                Err(_) => { let _ = rt.stop(name, 2).await; }
                            }
                        } else {
                            let _ = rt.stop(name, 2).await;
                        }
                        if !matches!(rt.inspect_unit(name).await, Ok(None | Some((_, false)))) {
                            warn!(%name, "container stop not confirmed");
                            continue;
                        }
                    } else if still_owned() {
                        if matches!(mode, StopMode::Graceful) {
                            request_graceful_stop(None, fifo_file.as_ref(), None).await;
                            if !wait_for_exit(&still_owned, Duration::from_secs(30)).await {
                                warn!(%id_sup, pid, "graceful stop timed out; requesting force stop");
                                let _ = events_sup.send(InstanceEvent::Log {
                                    instance_id: id_sup.clone(),
                                    line: LogLine {
                                        ts: Utc::now(),
                                        stream: "system".into(),
                                        line: "优雅停止超时（30s），尝试强制停止进程".into(),
                                    },
                                });
                            }
                        }
                        if !force_and_confirm(&still_owned, || force_kill(pid, None), Duration::from_secs(5)).await {
                            warn!(%id_sup, pid, "process stop not confirmed");
                            continue;
                        }
                    }
                    let _ = stop_metrics_tx.send(()).await;
                    let _ = stop_logs_tx.send(()).await;
                    let _ = stop_latest_tx.send(()).await;
                    let _ = events_sup.send(InstanceEvent::StatusChanged {
                        instance_id: id_sup,
                        status: InstanceStatus::Stopped,
                        at: Utc::now(),
                    });
                    break;
                }
                _ = tokio::time::sleep(Duration::from_secs(1)) => {
                    let alive = if let Some((name, rt)) = &container {
                        match rt.inspect_unit(name).await {
                            Ok(Some((_, running))) => running,
                            Ok(None) => false,
                            Err(_) => continue,
                        }
                    } else {
                        still_owned()
                    };
                    if !alive {
                        let _ = stop_metrics_tx.send(()).await;
                        let _ = stop_logs_tx.send(()).await;
                        let _ = stop_latest_tx.send(()).await;
                        let _ = events_sup.send(InstanceEvent::StatusChanged {
                            instance_id: id_sup,
                            // The engine can confirm exit after the stop RPC times out.
                            status: if container.is_some() && !requested { InstanceStatus::Crashed } else { InstanceStatus::Stopped },
                            at: Utc::now(),
                        });
                        break;
                    }
                }
            }
        }
    });

    tokio::spawn(metric_ticker(
        instance_id,
        pid,
        port,
        container_name.is_some(),
        events,
        stop_metrics_rx,
        live,
        Some(cmd_tx.clone()),
    ));

    info!(pid, "instance process adopted");
    Ok(ProcessHandle {
        child_id: pid,
        container_id,
        reattached,
        stop_tx,
        cmd_tx,
        container_name,
    })
}

pub fn process_snapshot(pid: u32) -> Option<(u64, Option<std::path::PathBuf>)> {
    if pid == 0 {
        return None;
    }
    let mut sys = System::new();
    let pid = Pid::from_u32(pid);
    sys.refresh_processes(ProcessesToUpdate::Some(&[pid]), true);
    let proc = sys.process(pid)?;
    Some((proc.start_time(), proc.cwd().map(|p| p.to_path_buf())))
}

pub fn process_matches(pid: u32, expected_start: Option<u64>, workdir: &str) -> bool {
    let Some((start, cwd)) = process_snapshot(pid) else {
        return false;
    };
    snapshot_matches(start, cwd, expected_start, workdir)
}

fn snapshot_matches(
    start: u64,
    cwd: Option<std::path::PathBuf>,
    expected_start: Option<u64>,
    workdir: &str,
) -> bool {
    if let Some(expected) = expected_start {
        if expected > 0 && start.abs_diff(expected) > 2 {
            return false;
        }
    }
    let Ok(want) = std::fs::canonicalize(workdir) else {
        return true;
    };
    if let Some(cwd) = cwd {
        if let Ok(got) = std::fs::canonicalize(&cwd) {
            return crate::wincompat::paths_equal(&got, &want);
        }
        return crate::wincompat::paths_equal(&cwd, &want);
    }
    true
}

pub fn pid_is_alive(pid: u32) -> bool {
    process_snapshot(pid).is_some()
}

async fn force_and_confirm<F: std::future::Future<Output = ()>>(
    alive: &impl Fn() -> bool,
    kill: impl FnOnce() -> F,
    timeout: Duration,
) -> bool {
    // Recheck the adopted start time after the graceful wait, before signalling a PID.
    if !alive() {
        return true;
    }
    kill().await;
    wait_for_exit(alive, timeout).await
}

async fn wait_for_exit(alive: &impl Fn() -> bool, timeout: Duration) -> bool {
    let start = tokio::time::Instant::now();
    while start.elapsed() < timeout {
        if !alive() {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    !alive()
}

#[cfg(unix)]
fn fifo_path(workdir: &str) -> std::path::PathBuf {
    std::path::PathBuf::from(workdir)
        .join(".cocktail")
        .join("stdin")
}

pub fn console_log_path(instance_id: &str) -> std::path::PathBuf {
    cocktail_shared::paths::data_dir()
        .join("logs")
        .join(format!("{instance_id}.console.log"))
}

fn open_console_log(instance_id: &str) -> anyhow::Result<std::fs::File> {
    let path = console_log_path(instance_id);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    Ok(std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?)
}

#[cfg(unix)]
fn ensure_fifo(path: &std::path::Path) -> anyhow::Result<()> {
    use std::os::unix::fs::FileTypeExt;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    if path.exists() {
        let ft = std::fs::metadata(path)?.file_type();
        if ft.is_fifo() {
            return Ok(());
        }
        std::fs::remove_file(path)?;
    }
    let s = path
        .to_str()
        .ok_or_else(|| anyhow::anyhow!("fifo path is not utf-8"))?;
    let cstr = std::ffi::CString::new(s)?;
    let rc = unsafe { libc::mkfifo(cstr.as_ptr(), 0o600) };
    if rc != 0 {
        anyhow::bail!(
            "mkfifo {}: {}",
            path.display(),
            std::io::Error::last_os_error()
        );
    }
    Ok(())
}

fn open_cmd_fifo(workdir: &str) -> anyhow::Result<std::fs::File> {
    #[cfg(unix)]
    {
        let path = fifo_path(workdir);
        ensure_fifo(&path)?;
        Ok(std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(path)?)
    }
    #[cfg(windows)]
    {
        crate::stdin_bridge::open_pipe_writer(workdir)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = workdir;
        anyhow::bail!("command fifo is not supported on this platform")
    }
}

async fn request_graceful_stop(
    stdin: Option<&Arc<Mutex<tokio::process::ChildStdin>>>,
    fifo: Option<&Arc<Mutex<std::fs::File>>>,
    container_name: Option<&str>,
) {
    if let Some(name) = container_name {
        if let Some(rt) = super::runtime::runtime() {
            // 优先通过 stdin attach 通道写入 `stop`，与普通控制台命令保持一致；
            // 老容器（open_stdin=false）attach 不可用时回退到 exec。
            if rt.write_container_stdin(name, b"stop\n").await.is_err() {
                let _ = rt.write_stdin_exec(name, "stop").await;
            }
        }
        return;
    }
    if let Some(fifo) = fifo {
        let mut guard = fifo.lock().await;
        let _ = std::io::Write::write_all(&mut *guard, b"stop\n");
        let _ = std::io::Write::flush(&mut *guard);
        return;
    }
    if let Some(stdin) = stdin {
        let mut guard = stdin.lock().await;
        let _ = guard.write_all(b"stop\n").await;
        let _ = guard.flush().await;
    }
}

async fn force_kill(pid: u32, container_name: Option<&str>) {
    if let Some(name) = container_name {
        if let Some(rt) = super::runtime::runtime() {
            let _ = rt.stop(name, 2).await;
            rt.forget_stdin_attach(name).await;
        }
        return;
    }
    if pid == 0 {
        return;
    }
    #[cfg(unix)]
    unsafe {
        libc::kill(pid as i32, libc::SIGKILL);
    }
    #[cfg(windows)]
    {
        let mut cmd = tokio::process::Command::new("taskkill");
        cmd.args(["/PID", &pid.to_string(), "/T", "/F"])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        crate::wincompat::hide_console(&mut cmd);
        let _ = cmd.status().await;
    }
}

async fn docker_forget_stdin_attach(name: &str) {
    if let Some(rt) = super::runtime::runtime() {
        rt.forget_stdin_attach(name).await;
    }
}

pub async fn docker_container_pid(name: &str) -> Option<u32> {
    let rt = super::runtime::runtime()?;
    rt.pid_of(name).await
}

async fn docker_write_stdin(name: &str, command: &str) -> anyhow::Result<()> {
    let rt = super::runtime::require_runtime().await?;
    write_engine_stdin(&rt, name, command).await
}

async fn write_engine_stdin(
    rt: &super::runtime::ContainerRuntime,
    name: &str,
    command: &str,
) -> anyhow::Result<()> {
    let line = format!("{command}\n");
    if rt
        .write_container_stdin(name, line.as_bytes())
        .await
        .is_ok()
    {
        return Ok(());
    }
    // stdin attach 不可用（例如容器以 open_stdin=false 创建）时回退到 exec 写 stdin。
    rt.write_stdin_exec(name, command).await
}

async fn follow_docker_logs(
    rt: Arc<super::runtime::ContainerRuntime>,
    name: String,
    instance_id: String,
    events: broadcast::Sender<InstanceEvent>,
    live: Arc<Mutex<LiveStats>>,
    mut stop_rx: mpsc::Receiver<()>,
) {
    use futures_util::StreamExt;
    let mut stream = rt.logs_stream(&name, 20);
    loop {
        tokio::select! {
            _ = stop_rx.recv() => break,
            frame = stream.next() => {
                let Some(frame) = frame else { break };
                let line = match frame {
                    Ok(l) => l,
                    Err(e) => {
                        warn!(error = %e, "container log stream error");
                        break;
                    }
                };

                let text = String::from_utf8_lossy(&line);
                for part in text.split_inclusive('\n') {
                    let trimmed = part.trim_end_matches(['\n', '\r']);
                    if trimmed.is_empty() {
                        continue;
                    }
                    let parsed = crate::util::parse_game_stats(trimmed);
                    {
                        let mut g = live.lock().await;
                        crate::util::merge_game_stats(&mut g.game, &parsed);
                        if crate::util::minecraft_ready(trimmed) {
                            g.ready = true;
                        }
                    }
                    let _ = events.send(InstanceEvent::Log {
                        instance_id: instance_id.clone(),
                        line: LogLine {
                            ts: Utc::now(),
                            stream: "stdout".into(),
                            line: trimmed.to_string(),
                        },
                    });
                }
            }
        }
    }
}

async fn follow_file(
    path: std::path::PathBuf,
    from_end: bool,
    stream: String,
    instance_id: String,
    events: broadcast::Sender<InstanceEvent>,
    live: Arc<Mutex<LiveStats>>,
    mut stop_rx: mpsc::Receiver<()>,
) {
    let mut offset = 0u64;
    if from_end {
        if let Ok(meta) = std::fs::metadata(&path) {
            offset = meta.len();
        }
    }
    let mut buf = LogBuffer::default();
    let mut chunk = vec![0; 256 * 1024];
    loop {
        tokio::select! {
            _ = stop_rx.recv() => break,
            _ = tokio::time::sleep(Duration::from_millis(400)) => {
                let Ok(mut file) = tokio::fs::File::open(&path).await else {
                    continue;
                };
                let Ok(meta) = file.metadata().await else { continue };
                let len = meta.len();
                if len < offset {
                    buf = LogBuffer::default();
                    offset = 0;
                }
                if len == offset {
                    continue;
                }
                if tokio::io::AsyncSeekExt::seek(&mut file, std::io::SeekFrom::Start(offset)).await.is_err() {
                    continue;
                }
                let Ok(n) = file.read(&mut chunk).await else { continue };
                offset += n as u64;
                buf.consume(&chunk[..n], &stream, &instance_id, &events, &live, true).await;
            }
        }
    }
}

async fn metric_ticker(
    instance_id: String,
    child_id: u32,
    port: u16,
    docker: bool,
    events: broadcast::Sender<InstanceEvent>,
    mut stop_rx: mpsc::Receiver<()>,
    live: Arc<Mutex<LiveStats>>,
    cmd_tx: Option<mpsc::Sender<String>>,
) {
    let mut sys = System::new();
    let mut interval = tokio::time::interval(Duration::from_secs(3));
    let mut net_prev = super::netmon::NetCounters::default();
    let mut demo_tick = 0u32;
    let mut probe_n = 0u32;
    if child_id != 0 {
        sys.refresh_processes(ProcessesToUpdate::All, true);
    }
    loop {
        tokio::select! {
            _ = stop_rx.recv() => break,
            _ = interval.tick() => {
                probe_n = probe_n.wrapping_add(1);
                if probe_n % 10 == 2 {
                    let ready = live.lock().await.ready;
                    if ready {
                        if let Some(tx) = &cmd_tx {
                            let _ = tx.try_send("tps".into());
                        }
                    }
                }
                let (cpu_pct, memory_mib) = if child_id == 0 {
                    (1.5_f32, 64.0_f32)
                } else {
                    let pid = Pid::from_u32(child_id);
                    sys.refresh_processes(ProcessesToUpdate::Some(&[pid]), true);
                    if let Some(proc) = sys.process(pid) {
                        let cpu = proc.cpu_usage();
                        let mem_mib = proc.memory() as f32 / (1024.0 * 1024.0);
                        (cpu, mem_mib)
                    } else {
                        (0.0, 0.0)
                    }
                };
                let game = live.lock().await.game.clone();
                let net = if child_id == 0 {
                    demo_tick = demo_tick.wrapping_add(1);
                    super::netmon::demo_sample(demo_tick, &net_prev)
                } else {
                    let pid = child_id;
                    let prev = net_prev.clone();
                    tokio::task::spawn_blocking(move || {
                        super::netmon::sample(port, pid, docker, &prev)
                    })
                    .await
                    .unwrap_or_else(|_| super::netmon::NetSample::default())
                };
                net_prev = net.counters.clone();
                let sample = MetricSample {
                    ts: Utc::now(),
                    cpu_pct,
                    memory_mib,
                    tps: game.tps,
                    players: game.players.unwrap_or(0),
                    mspt: game.mspt,
                    players_max: game.players_max,
                    entities: game.entities,
                    chunks: game.chunks,
                    gc_count: game.gc_delta,
                    heap_used_mib: game.heap_used_mib,
                    heap_max_mib: game.heap_max_mib,
                    net_rx_bps: net.rx_bps,
                    net_tx_bps: net.tx_bps,
                    net_connections: net.connections,
                    net_unique_ips: net.unique_ips,
                    net_listen: net.listen,
                    net_peers: net.peers,
                    net_syn_recv: net.syn_recv,
                    net_time_wait: net.time_wait,
                    net_fin_wait: net.fin_wait,
                    net_udp: net.udp,
                    net_rx_pps: net.rx_pps,
                    net_tx_pps: net.tx_pps,
                    net_rx_bytes: net.rx_bytes,
                    net_tx_bytes: net.tx_bytes,
                    net_session_rx: net.session_rx,
                    net_session_tx: net.session_tx,
                    net_peak_rx_bps: net.peak_rx_bps,
                    net_peak_tx_bps: net.peak_tx_bps,
                    net_drops: net.drops,
                    net_errors: net.errors,
                    net_rtt_ms: net.rtt_ms,
                    net_ping_online: net.ping_online,
                    net_ping_max: net.ping_max,
                    net_ping_version: net.ping_version,
                    net_source: Some(net.source.into()),
                    net_alerts: net.alerts,
                };
                if events
                    .send(InstanceEvent::Metric {
                        instance_id: instance_id.clone(),
                        sample,
                    })
                    .is_err()
                {
                    break;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[tokio::test]
    async fn force_requires_exit_and_skips_reused_pid() {
        use std::{cell::Cell, time::Duration};
        let start = Cell::new(Some(100));
        let owned = || start.get() == Some(100);
        assert!(!super::force_and_confirm(&owned, || async {}, Duration::ZERO).await);
        assert!(
            super::force_and_confirm(&owned, || async { start.set(None) }, Duration::ZERO).await
        );
        start.set(Some(101));
        assert!(
            super::force_and_confirm(
                &owned,
                || async { panic!("replacement signalled") },
                Duration::ZERO
            )
            .await
        );
    }

    #[test]
    fn log_buffer_bounds_and_preserves_split_utf8() {
        let mut buf = super::LogBuffer::default();
        buf.append(&vec![b'x'; super::MAX_LOG_LINE + 1]);
        assert_eq!(buf.bytes.len(), super::MAX_LOG_LINE);
        assert!(buf.finish().ends_with("[truncated]"));
        buf.append(&[0xe2]);
        buf.append(&[0x82, 0xac, 13]);
        assert_eq!(buf.finish(), "\u{20ac}");
    }

    use super::wrap_script_command;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn plain_binary_passes_through() {
        let (bin, out) = wrap_script_command("java", &args(&["-jar", "server.jar", "nogui"]));
        assert_eq!(bin, "java");
        assert_eq!(out, args(&["-jar", "server.jar", "nogui"]));
    }

    #[test]
    fn batch_script_wrapped_in_cmd() {
        let (bin, out) = wrap_script_command("C:/servers/start.bat", &args(&["--nogui"]));
        assert_eq!(bin, "cmd.exe");
        assert_eq!(out, args(&["/C", "C:/servers/start.bat", "--nogui"]));
    }

    #[test]
    fn shell_script_wrapped_in_sh() {
        let (bin, out) = wrap_script_command("start.sh", &args(&["--nogui"]));
        assert_eq!(bin, "sh");
        assert_eq!(out, args(&["start.sh", "--nogui"]));
    }
}
