use std::collections::HashMap;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use tokio::sync::broadcast;
use tokio_tungstenite::tungstenite::Message;
use tracing::{error, info, warn};

use crate::instance::process::{self, ProcessHandle, StopMode};
use crate::instance::{InstanceEvent, InstanceSpec, InstanceStatus, RuntimeKind, files};
use crate::proto::{AgentDown, AgentUp, ApplyInstance};
use crate::util;

type Events = broadcast::Sender<(uuid::Uuid, InstanceEvent)>;

struct Live {
    run: uuid::Uuid,
    spec: InstanceSpec,
    generation: u64,
    handle: Option<ProcessHandle>,
}

pub async fn run_agent() -> anyhow::Result<()> {
    crate::wincompat::enable_utf8_console();
    tracing_subscriber::fmt()
        .with_writer(cocktail_shared::logging::LogWriter::default)
        .event_format(cocktail_shared::logging::CocktailFormat)
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("cocktail_control=info")),
        )
        .init();

    let plane = std::env::var("COCKTAIL_PLANE")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "http://127.0.0.1:11011".into());
    let token = std::env::var("COCKTAIL_NODE_TOKEN").map_err(|_| {
        anyhow::anyhow!("需要环境变量 COCKTAIL_NODE_TOKEN（在控制面「节点」页创建节点时生成）")
    })?;
    let ws = plane_to_ws(&plane, &token)?;
    crate::try_spawn_init().await?;
    info!(%ws, "cocktail-agent connecting");

    let (events, _) = broadcast::channel(512);
    let mut lives: HashMap<String, Live> = HashMap::new();
    loop {
        if let Err(e) = serve_once(&ws, &mut lives, events.clone()).await {
            warn!(error = %e, "agent session ended, retry in 3s");
        }
        tokio::time::sleep(Duration::from_secs(3)).await;
    }
}

fn plane_to_ws(plane: &str, token: &str) -> anyhow::Result<String> {
    let base = plane.trim_end_matches('/');
    let ws_base = if let Some(rest) = base.strip_prefix("https://") {
        format!("wss://{rest}")
    } else if let Some(rest) = base.strip_prefix("http://") {
        format!("ws://{rest}")
    } else if let Some(rest) = base.strip_prefix("wss://") {
        format!("wss://{rest}")
    } else if let Some(rest) = base.strip_prefix("ws://") {
        format!("ws://{rest}")
    } else {
        format!("ws://{base}")
    };
    let enc = urlencoding_lite(token);
    Ok(format!("{ws_base}/api/v1/agent/ws?token={enc}"))
}

fn urlencoding_lite(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

async fn serve_once(
    url: &str,
    lives: &mut HashMap<String, Live>,
    events: Events,
) -> anyhow::Result<()> {
    let (ws, _) = tokio_tungstenite::connect_async(url).await?;
    let (mut sink, mut stream) = ws.split();
    let hello = AgentUp::Hello {
        hostname: hostname(),
        os: std::env::consts::OS.to_string(),
        arch: std::env::consts::ARCH.to_string(),
        protocol_version: crate::proto::PROTOCOL_VERSION,
    };
    sink.send(Message::Text(serde_json::to_string(&hello)?.into()))
        .await?;

    let mut ev_rx = events.subscribe();
    let mut beat = tokio::time::interval(Duration::from_secs(15));
    let mut net_prev = crate::hostnet::HostNetPrev::default();

    loop {
        tokio::select! {
            _ = beat.tick() => {
                sink.send(Message::Text(serde_json::to_string(&sample_heartbeat(&mut net_prev))?.into()))
                    .await?;
            }
            ev = ev_rx.recv() => {
                match ev {
                    Ok((run,event)) => {
                        if let Some(up) = forward_event(lives,run,event) {
                            sink.send(Message::Text(serde_json::to_string(&up)?.into())).await?;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(_) => break,
                }
            }
            incoming = stream.next() => {
                match incoming {
                    Some(Ok(Message::Text(text))) => {
                        let down: AgentDown = serde_json::from_str(&text)?;
                        let seq = down.seq();
                        if let Some(up) = apply_down(lives, down, events.clone()).await {
                            sink.send(Message::Text(serde_json::to_string(&up)?.into())).await?;
                        }
                        if seq > 0 {
                            let ack = AgentUp::Ack { seq };
                            sink.send(Message::Text(serde_json::to_string(&ack)?.into())).await?;
                        }
                    }
                    Some(Ok(Message::Ping(p))) => {
                        sink.send(Message::Pong(p)).await?;
                    }
                    Some(Ok(Message::Close(_))) | None => break,
                    Some(Err(e)) => return Err(e.into()),
                    _ => {}
                }
            }
        }
    }
    Ok(())
}

// Tag at the source, before queued events can race another Apply or a reconnect.
// A repeated Apply can keep the same process even when its generation changes.
fn run_events(run: uuid::Uuid, events: Events) -> broadcast::Sender<InstanceEvent> {
    let (tx, mut rx) = broadcast::channel(512);
    tokio::spawn(async move {
        loop {
            match rx.recv().await {
                Ok(event) => {
                    let _ = events.send((run, event));
                }
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(broadcast::error::RecvError::Closed) => break,
            }
        }
    });
    tx
}

fn forward_event(
    lives: &mut HashMap<String, Live>,
    run: uuid::Uuid,
    event: InstanceEvent,
) -> Option<AgentUp> {
    let id = match &event {
        InstanceEvent::Log { instance_id, .. }
        | InstanceEvent::Metric { instance_id, .. }
        | InstanceEvent::StatusChanged { instance_id, .. } => instance_id,
        InstanceEvent::DownloadProgress { .. } => return None,
    };
    let live = lives.get_mut(id)?;
    if live.run != run {
        return None;
    }
    Some(match event {
        InstanceEvent::Log { instance_id, line } => AgentUp::Log { instance_id, line },
        InstanceEvent::Metric {
            instance_id,
            sample,
        } => AgentUp::Metric {
            instance_id,
            sample,
        },
        InstanceEvent::StatusChanged {
            instance_id,
            status,
            ..
        } => {
            if matches!(status, InstanceStatus::Stopped | InstanceStatus::Crashed) {
                live.handle = None;
                live.run = uuid::Uuid::new_v4();
            }
            let pid = live.handle.as_ref().map(|h| h.child_id).filter(|p| *p > 0);
            AgentUp::Status {
                instance_id,
                status,
                pid,
                stop_seq: None,
            }
        }
        InstanceEvent::DownloadProgress { .. } => return None,
    })
}

async fn apply_down(
    lives: &mut HashMap<String, Live>,
    down: AgentDown,
    events: Events,
) -> Option<AgentUp> {
    match down {
        AgentDown::Welcome { instances, .. } => {
            for inst in instances {
                apply_one(lives, inst, events.clone()).await;
            }
        }
        AgentDown::Apply { instance, .. } => {
            apply_one(lives, instance, events).await;
        }
        AgentDown::Stop { instance_id, seq } => {
            let live = lives.get_mut(&instance_id)?;
            live.spec.desired_running = false;
            if let Err(e) = stop_live(&instance_id, live).await {
                warn!(%instance_id, error = %e, "agent stop unconfirmed");
                return None;
            }
            return Some(AgentUp::Status {
                instance_id,
                status: InstanceStatus::Stopped,
                pid: None,
                stop_seq: Some(seq),
            });
        }
        AgentDown::Command {
            instance_id,
            command,
            ..
        } => {
            if let Some(live) = lives.get(&instance_id) {
                if let Some(h) = live.handle.as_ref() {
                    let _ = h.send_command(command).await;
                }
            }
        }
    }
    None
}

async fn apply_one(lives: &mut HashMap<String, Live>, inst: ApplyInstance, events: Events) {
    let id = inst.id.clone();
    let desired = inst.spec.desired_running;
    let entry = lives.entry(id.clone()).or_insert(Live {
        run: uuid::Uuid::new_v4(),
        spec: inst.spec.clone(),
        generation: inst.generation,
        handle: None,
    });
    entry.spec = inst.spec;
    entry.generation = inst.generation;
    if desired {
        if let Some(handle) = entry.handle.as_ref() {
            if !handle.available().await {
                let alive = if let Some(name) = &handle.container_name {
                    process::docker_container_running(name, entry.spec.runtime).await
                } else {
                    process::pid_is_alive(handle.child_id).await
                };
                match alive {
                    Ok(true) => {
                        let run = uuid::Uuid::new_v4();
                        match process::adopt_running(
                            id.clone(),
                            handle.child_id,
                            handle.start_time,
                            entry.spec.workdir.clone(),
                            run_events(run, events.clone()),
                            handle
                                .container_name
                                .clone()
                                .map(|name| (name, entry.spec.runtime)),
                            true,
                            entry.spec.port,
                        )
                        .await
                        {
                            Ok(handle) => {
                                entry.run = run;
                                entry.handle = Some(handle);
                            }
                            Err(e) => {
                                warn!(%id, error = %e, "agent reattach failed");
                                return;
                            }
                        }
                    }
                    Ok(false) => entry.handle = None,
                    Err(e) => {
                        warn!(%id, error = %e, "agent runtime unavailable");
                        return;
                    }
                }
            }
        }
        if entry.handle.is_none() {
            entry.run = uuid::Uuid::new_v4();
            let source = run_events(entry.run, events);
            match spawn_live(&id, &entry.spec, source.clone()).await {
                Ok(handle) => {
                    entry.handle = Some(handle);
                    let _ = source.send(InstanceEvent::StatusChanged {
                        instance_id: id,
                        status: InstanceStatus::Starting,
                        at: chrono::Utc::now(),
                    });
                }
                Err(e) => {
                    error!(error = %e, %id, "agent failed to start instance");
                    let _ = source.send(InstanceEvent::StatusChanged {
                        instance_id: id,
                        status: InstanceStatus::Crashed,
                        at: chrono::Utc::now(),
                    });
                }
            }
        }
    } else {
        if let Err(e) = stop_live(&id, entry).await {
            warn!(%id, error = %e, "agent stop unconfirmed");
            return;
        }
        let _ = events.send((
            entry.run,
            InstanceEvent::StatusChanged {
                instance_id: id,
                status: InstanceStatus::Stopped,
                at: chrono::Utc::now(),
            },
        ));
    }
}

async fn stop_live(id: &str, live: &mut Live) -> anyhow::Result<()> {
    if let Some(handle) = live.handle.as_ref() {
        handle.stop(StopMode::Graceful).await?;
    } else {
        anyhow::ensure!(
            process::lookup(id).await?.is_none(),
            "runtime still registered without an agent handle"
        );
    }
    live.run = uuid::Uuid::new_v4();
    live.handle = None;
    Ok(())
}

async fn spawn_live(
    id: &str,
    spec: &InstanceSpec,
    events: broadcast::Sender<InstanceEvent>,
) -> anyhow::Result<ProcessHandle> {
    let workdir = spec.workdir.clone();
    let mut command = spec.command.clone();
    let mut args = spec.args.clone();
    if command.is_none() || (command.as_deref() == Some("java") && args.is_empty()) {
        if files::jar_exists(&workdir, "server.jar").await? {
            let (cmd, a) = util::java_jar_startup("server.jar");
            command = Some(cmd);
            args = a;
        } else if spec.core != "demo" {
            anyhow::bail!("未配置启动命令且找不到 server.jar");
        }
    }
    let seed_port = match spec.runtime {
        RuntimeKind::Docker | RuntimeKind::Podman => 25565,
        RuntimeKind::Process => spec.port,
    };
    files::ensure_seed_files(&workdir, seed_port, spec.eula_accepted).await?;
    let docker_image = spec
        .docker_image
        .clone()
        .unwrap_or_else(|| "eclipse-temurin:21-jre".into());
    let docker_image = if docker_image.is_empty() || docker_image.starts_with("eclipse-temurin:") {
        crate::java::docker_image_for(
            spec.java_major
                .unwrap_or_else(|| crate::java::recommended_java_major(spec.mc_version.as_deref())),
        )
    } else {
        docker_image
    };
    let command = if spec.runtime == RuntimeKind::Process
        && command.as_deref().is_some_and(util::is_java_command)
    {
        let bin =
            crate::java::ensure_for_spec(&workdir, spec.java_major, spec.mc_version.as_deref())
                .await?;
        crate::java::rewrite_java_command(command, &bin)
    } else {
        command
    };
    match spec.runtime {
        RuntimeKind::Docker | RuntimeKind::Podman => {
            crate::instance::container::spawn_docker_instance(
                id.to_string(),
                workdir,
                command,
                args,
                spec.memory_mib,
                spec.port,
                spec.cpu_limit,
                spec.runtime,
                &docker_image,
                events,
            )
            .await
        }
        RuntimeKind::Process => {
            process::spawn_instance(
                id.to_string(),
                workdir,
                command,
                args,
                spec.memory_mib,
                spec.port,
                events,
            )
            .await
        }
    }
}

fn sample_heartbeat(prev: &mut crate::hostnet::HostNetPrev) -> AgentUp {
    let mut sys = sysinfo::System::new();
    sys.refresh_cpu_all();
    sys.refresh_memory();
    let (sample, next) = crate::hostnet::sample(prev, 0.0);
    *prev = next;
    let nic_stats = sample
        .nics
        .iter()
        .map(|n| crate::proto::NicStat {
            name: n.name.clone(),
            rx_bytes: n.rx_bytes,
            tx_bytes: n.tx_bytes,
            rx_pkts: 0,
            tx_pkts: 0,
        })
        .collect();
    AgentUp::Heartbeat {
        cpu_pct: sys.global_cpu_usage(),
        memory_mib: (sys.used_memory() as f32) / (1024.0 * 1024.0),
        rx_bps: sample.rx_bps,
        tx_bps: sample.tx_bps,
        nic_stats,
        tcp_states: crate::proto::TcpStates {
            estab: sample.tcp_estab,
            syn_recv: sample.syn_recv,
            time_wait: sample.time_wait,
        },
    }
}

fn hostname() -> String {
    std::env::var("HOSTNAME")
        .ok()
        .filter(|s| !s.is_empty())
        .or_else(|| {
            std::fs::read_to_string("/etc/hostname")
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        })
        .unwrap_or_else(|| "agent".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn delayed_exit_does_not_clear_replacement_after_reconnect() {
        let id = uuid::Uuid::new_v4().to_string();
        let spec: InstanceSpec = serde_json::from_value(serde_json::json!({
            "name":"agent-demo","core":"demo","workdir":files::default_instance_root(&id),
            "desired_running":true,"port":26729
        }))
        .unwrap();
        let req = |generation| ApplyInstance {
            id: id.clone(),
            spec: spec.clone(),
            generation,
        };
        let mut lives = HashMap::new();
        let (events, mut rx) = broadcast::channel(64);
        apply_one(&mut lives, req(1), events.clone()).await;
        let old = lives[&id].run;
        let result = apply_down(
            &mut lives,
            AgentDown::Stop {
                instance_id: id.clone(),
                seq: 7,
            },
            events.clone(),
        )
        .await;
        assert!(matches!(
            result,
            Some(AgentUp::Status {
                status: InstanceStatus::Stopped,
                stop_seq: Some(7),
                ..
            })
        ));
        apply_one(&mut lives, req(3), events.clone()).await;
        let current = lives[&id].run;
        assert_ne!(old, current);
        apply_down(
            &mut lives,
            AgentDown::Welcome {
                node_id: "node".into(),
                instances: vec![req(3)],
                protocol_version: crate::proto::PROTOCOL_VERSION,
            },
            events.clone(),
        )
        .await;
        let end = |status| InstanceEvent::StatusChanged {
            instance_id: id.clone(),
            status,
            at: chrono::Utc::now(),
        };
        for status in [
            InstanceStatus::Stopped,
            InstanceStatus::Crashed,
            InstanceStatus::Stopped,
        ] {
            assert!(forward_event(&mut lives, old, end(status)).is_none());
        }
        let live = &lives[&id];
        assert!(live.spec.desired_running);
        assert_eq!(live.run, current);
        let handle = live.handle.as_ref().unwrap();
        assert!(handle.available().await);
        handle.stop(StopMode::Force).await.unwrap();
        let mut exits = 0;
        tokio::time::timeout(Duration::from_secs(3), async {
            while exits == 0 {
                let (run, ev) = rx.recv().await.unwrap();
                if let Some(AgentUp::Status {
                    status: InstanceStatus::Stopped | InstanceStatus::Crashed,
                    ..
                }) = forward_event(&mut lives, run, ev)
                {
                    assert_eq!(run, current);
                    exits += 1;
                }
            }
        })
        .await
        .unwrap();
        assert!(forward_event(&mut lives, current, end(InstanceStatus::Stopped)).is_none());
        assert!(lives[&id].handle.is_none());
    }
}
