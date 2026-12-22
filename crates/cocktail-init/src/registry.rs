//! Init owns live handles. Control owns configuration, authorization and placement.
use crate::{
    container, process, proto,
    server::{Server, parse_params},
};
use cocktail_shared::{
    model::{InstanceEvent, InstanceStatus},
    runtime::*,
};
use std::{
    collections::HashMap,
    sync::{Arc, OnceLock},
    time::Duration,
};
use tokio::sync::{Mutex, broadcast, watch};

#[derive(Debug, serde::Deserialize)]
struct UnitContainerSpawnParams {
    unit_id: String,
    engine: String,
    image: String,
    #[serde(default)]
    command: Option<String>,
    #[serde(default)]
    args: Vec<String>,
    workdir: String,
    #[serde(default)]
    host_port: u16,
    #[serde(default)]
    container_port: u16,
    #[serde(default)]
    memory_mib: u32,
    #[serde(default)]
    cpu_limit: Option<f32>,
    #[serde(default)]
    env: Vec<String>,
}

#[derive(Debug, serde::Deserialize)]
struct UnitContainerRef {
    engine: String,
    name: String,
}

#[derive(Debug, serde::Deserialize)]
struct UnitContainerExec {
    engine: String,
    name: String,
    command: String,
}

struct Entry {
    engine: cocktail_shared::model::RuntimeKind,
    info: HandleInfo,
    workdir: std::path::PathBuf,
    handle: process::ProcessHandle,
    done: watch::Sender<bool>,
}

fn directory_identity(path: &str) -> std::path::PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.into())
}

impl Entry {
    fn stopping(&self) -> bool {
        self.done.receiver_count() > 0
    }

    fn matches_adoption(
        &self,
        engine: cocktail_shared::model::RuntimeKind,
        pid: u32,
        start: Option<u64>,
        container: Option<&str>,
        workdir: &str,
    ) -> bool {
        if self.engine != engine || self.info.container_name.as_deref() != container {
            return false;
        }
        // Engine PIDs may change or be unavailable, and never identify a host process.
        if container.is_some() {
            return true;
        }
        let requested = directory_identity(workdir);
        let same_dir = self.workdir == requested
            || (cfg!(windows) && crate::wincompat::paths_equal(&self.workdir, &requested));
        same_dir && self.info.child_id == pid && (start.is_none() || self.info.start_time == start)
    }
}

pub struct Registry {
    entries: Mutex<HashMap<String, Entry>>,
    events: broadcast::Sender<RuntimeEvent>,
    pending: std::sync::Mutex<HashMap<String, String>>,
}

pub(crate) struct Reservation {
    registry: Arc<Registry>,
    instance_id: String,
}
impl Drop for Reservation {
    fn drop(&mut self) {
        self.registry
            .pending
            .lock()
            .unwrap()
            .remove(&self.instance_id);
    }
}

impl Registry {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            entries: Mutex::new(HashMap::new()),
            events: broadcast::channel(4096).0,
            pending: std::sync::Mutex::new(HashMap::new()),
        })
    }

    pub fn subscribe(&self) -> broadcast::Receiver<RuntimeEvent> {
        self.events.subscribe()
    }

    /// Reserve a stopped instance until its files have been replaced. This
    /// protects the runtime even if the control connection is lost mid-restore.
    pub(crate) async fn reserve_restore(
        self: &Arc<Self>,
        instance_id: &str,
    ) -> anyhow::Result<Reservation> {
        let entries = self.entries.lock().await;
        anyhow::ensure!(
            !entries.contains_key(instance_id),
            "instance is still managed by runtime"
        );
        let mut pending = self.pending.lock().unwrap();
        anyhow::ensure!(
            !pending.contains_key(instance_id),
            "instance launch or restore in progress"
        );
        // Launch tokens are nonempty. An empty token represents a restore.
        pending.insert(instance_id.to_string(), String::new());
        Ok(Reservation {
            registry: Arc::clone(self),
            instance_id: instance_id.to_string(),
        })
    }

    pub async fn launch(self: &Arc<Self>, request: LaunchRequest) -> anyhow::Result<HandleInfo> {
        let LaunchRequest {
            token,
            instance_id,
            workdir,
            port,
            kind,
        } = request;
        anyhow::ensure!(
            !token.is_empty() && !instance_id.is_empty(),
            "empty runtime identity"
        );
        let entries = self.entries.lock().await;
        if let Some(entry) = entries.get(&instance_id) {
            if let LaunchKind::Adopt {
                engine,
                pid,
                expected_start,
                container_name,
                ..
            } = &kind
            {
                anyhow::ensure!(!entry.stopping(), "instance is stopping");
                anyhow::ensure!(
                    entry.matches_adoption(
                        *engine,
                        *pid,
                        *expected_start,
                        container_name.as_deref(),
                        &workdir
                    ),
                    "managed instance identity mismatch"
                );
                return Ok(entry.info.clone());
            }
            anyhow::bail!("instance already managed or stopping");
        }
        anyhow::ensure!(
            !entries.values().any(|e| e.info.token == token),
            "duplicate runtime token"
        );
        {
            let mut pending = self.pending.lock().unwrap();
            anyhow::ensure!(
                !pending.contains_key(&instance_id),
                "instance launch or restore in progress"
            );
            anyhow::ensure!(
                !pending.values().any(|t| t == &token),
                "runtime token launch in progress"
            );
            pending.insert(instance_id.clone(), token.clone());
        }
        let _reservation = Reservation {
            registry: Arc::clone(self),
            instance_id: instance_id.clone(),
        };
        drop(entries);
        // Subscribe before launch: even an immediately exiting child must be observed.
        let (events, mut rx) = broadcast::channel(4096);
        let engine = match &kind {
            LaunchKind::Container { engine, .. } | LaunchKind::Adopt { engine, .. } => *engine,
            LaunchKind::Process { .. } => Default::default(),
        };
        let registered_dir = workdir.clone();
        let mut container_runtime = None;
        let handle = match kind {
            LaunchKind::Process {
                command,
                args,
                memory_mib,
            } => {
                process::spawn_instance(
                    instance_id.clone(),
                    workdir,
                    command,
                    args,
                    memory_mib,
                    port,
                    events,
                )
                .await?
            }
            LaunchKind::Container {
                engine,
                command,
                args,
                memory_mib,
                cpu_limit,
                image,
            } => {
                let rt = crate::runtime::instance_engine(engine).await?;
                container_runtime = Some(rt.clone());
                container::spawn_docker_instance(
                    rt,
                    instance_id.clone(),
                    workdir,
                    command,
                    args,
                    memory_mib,
                    port,
                    cpu_limit,
                    &image,
                    events,
                )
                .await?
            }
            LaunchKind::Adopt {
                engine,
                pid,
                expected_start,
                container_name,
                reattached,
            } => {
                let container = if let Some(name) = container_name {
                    let rt = crate::runtime::instance_engine(engine).await?;
                    let Some((id, true)) = rt.inspect_unit(&name).await? else {
                        anyhow::bail!("container is not running");
                    };
                    container_runtime = Some(rt.clone());
                    Some((name, id, rt))
                } else {
                    None
                };
                process::adopt_running(
                    instance_id.clone(),
                    pid,
                    expected_start,
                    workdir,
                    events,
                    container,
                    reattached,
                    port,
                )
                .await?
            }
        };
        let info = HandleInfo {
            token: token.clone(),
            child_id: handle.child_id,
            reattached: handle.reattached,
            container_name: handle.container_name.clone(),
            start_time: process::process_snapshot(handle.child_id).map(|(t, _)| t),
        };
        let (done, _) = watch::channel(false);
        let mut entries = self.entries.lock().await;
        entries.insert(
            instance_id.clone(),
            Entry {
                engine,
                info: info.clone(),
                workdir: directory_identity(&registered_dir),
                handle,
                done,
            },
        );
        drop(entries);
        let registry = Arc::clone(self);
        tokio::spawn(async move {
            loop {
                let event = match rx.recv().await {
                    Ok(event) => event,
                    Err(broadcast::error::RecvError::Lagged(n)) => {
                        tracing::warn!(instance_id, n, "runtime event receiver lagged");
                        continue;
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                };
                let terminal = matches!(
                    &event,
                    InstanceEvent::StatusChanged {
                        status: InstanceStatus::Stopped | InstanceStatus::Crashed,
                        ..
                    }
                );
                if terminal {
                    let mut entries = registry.entries.lock().await;
                    if entries
                        .get(&instance_id)
                        .is_some_and(|e| e.info.token == token)
                    {
                        let entry = entries.remove(&instance_id).unwrap();
                        // Release a stopped container's name before forwarding the terminal
                        // event. Never force-remove a running or newly replaced container.
                        if let (Some(name), Some(rt)) =
                            (&entry.handle.container_id, &container_runtime)
                        {
                            rt.forget_stdin_attach(name).await;
                            let cleanup = match rt.inspect_unit(name).await {
                                Ok(Some((id, false))) => rt.remove_stopped_unit(&id).await,
                                Ok(_) => Ok(()),
                                Err(error) => Err(error),
                            };
                            if let Err(error) = cleanup {
                                tracing::warn!(%error, name, "container cleanup failed");
                            }
                        }
                        let _ = entry.done.send(true);
                    }
                }
                let pushed = RuntimeEvent {
                    token: token.clone(),
                    event,
                };
                let _ = registry.events.send(pushed.clone());
                if let Ok(params) = serde_json::to_value(pushed) {
                    crate::events::emit(INSTANCE_EVENT, params);
                }
                if terminal {
                    break;
                }
            }
        });
        Ok(info)
    }

    pub async fn stop(&self, request: StopRequest) -> anyhow::Result<()> {
        let (handle, mut done) = {
            let entries = self.entries.lock().await;
            let entry = entries
                .values()
                .find(|e| e.info.token == request.token)
                .ok_or_else(|| anyhow::anyhow!("runtime handle expired"))?;
            // The first waiter dispatches the request. A timeout or cancellation
            // drops its subscription, leaving the handle available for retry.
            let dispatch = (!entry.stopping()).then(|| entry.handle.clone());
            (dispatch, entry.done.subscribe())
        };
        if let Some(handle) = handle {
            handle.stop(request.mode).await;
        }
        tokio::time::timeout(Duration::from_secs(50), async {
            while !*done.borrow_and_update() {
                done.changed().await?;
            }
            Ok::<_, anyhow::Error>(())
        })
        .await
        .map_err(|_| anyhow::anyhow!("instance stop not confirmed within 50s"))??;
        Ok(())
    }

    pub async fn command(&self, request: CommandRequest) -> anyhow::Result<()> {
        let entries = self.entries.lock().await;
        let entry = entries
            .values()
            .find(|e| e.info.token == request.token)
            .ok_or_else(|| anyhow::anyhow!("runtime handle expired"))?;
        anyhow::ensure!(!entry.stopping(), "instance is stopping");
        let handle = entry.handle.clone();
        drop(entries);
        handle.send_command(request.command).await
    }

    pub async fn lookup(&self, instance_id: &str) -> Option<HandleInfo> {
        self.entries
            .lock()
            .await
            .get(instance_id)
            .map(|entry| entry.info.clone())
    }

    pub async fn status(&self, token: &str) -> Option<HandleInfo> {
        self.entries
            .lock()
            .await
            .values()
            .find(|e| e.info.token == token)
            .map(|e| e.info.clone())
    }
}

pub fn registry() -> &'static Arc<Registry> {
    static REGISTRY: OnceLock<Arc<Registry>> = OnceLock::new();
    REGISTRY.get_or_init(Registry::new)
}

fn encode<T: serde::Serialize>(result: anyhow::Result<T>) -> proto::RpcResult {
    result
        .and_then(|value| Ok(serde_json::to_value(value)?))
        .map_err(|e| proto::Error::internal(format!("{e:#}")))
}

pub fn register(server: &mut Server) {
    server.register("process.launch", |p| async move {
        encode(registry().launch(parse_params(p)?).await)
    });
    server.register("process.stop", |p| async move {
        encode(registry().stop(parse_params(p)?).await)
    });
    server.register("process.command", |p| async move {
        encode(registry().command(parse_params(p)?).await)
    });
    server.register("process.lookup", |p| async move {
        let p: InstanceIdRequest = parse_params(p)?;
        encode(Ok(registry().lookup(&p.instance_id).await))
    });
    server.register("process.status", |p| async move {
        let p: HandleRequest = parse_params(p)?;
        encode(Ok(registry().status(&p.token).await))
    });
    server.register("process.snapshot", |p| async move {
        let p: PidRequest = parse_params(p)?;
        encode(Ok(process::process_snapshot(p.pid)))
    });
    server.register("process.matches", |p| async move {
        let p: MatchRequest = parse_params(p)?;
        encode(Ok(process::process_matches(
            p.pid,
            p.expected_start,
            &p.workdir,
        )))
    });
    server.register("process.alive", |p| async move {
        let p: PidRequest = parse_params(p)?;
        encode(Ok(process::pid_is_alive(p.pid)))
    });
    server.register("container.unit_spawn", |p| async move {
        let p: UnitContainerSpawnParams = match parse_params(p) {
            Ok(p) => p,
            Err(e) => return Err(e),
        };
        encode(
            container::spawn_unit_container(
                p.unit_id,
                p.engine,
                p.image,
                p.command,
                p.args,
                p.workdir,
                p.host_port,
                p.container_port,
                p.memory_mib,
                p.cpu_limit,
                p.env,
            )
            .await,
        )
    });
    server.register("container.unit_stop", |p| async move {
        let p: UnitContainerRef = match parse_params(p) {
            Ok(p) => p,
            Err(e) => return Err(e),
        };
        encode(container::stop_unit_container(&p.engine, &p.name).await)
    });
    server.register("container.unit_exec", |p| async move {
        let p: UnitContainerExec = match parse_params(p) {
            Ok(p) => p,
            Err(e) => return Err(e),
        };
        encode(container::exec_unit_container(&p.engine, &p.name, &p.command).await)
    });
    server.register("container.unit_status", |p| async move {
        let p: UnitContainerRef = match parse_params(p) {
            Ok(p) => p,
            Err(e) => return Err(e),
        };
        encode(container::status_unit_container(&p.engine, p.name).await)
    });
    server.register("container.status", |_| async {
        encode(Ok(container::docker_status().await))
    });
    server.register("container.images", |_| async {
        encode(container::list_images().await)
    });
    server.register("container.pull", |p| async move {
        let p: NameRequest = parse_params(p)?;
        encode(container::pull_image(&p.name).await)
    });
    server.register("container.pid", |p| async move {
        let p: ContainerRequest = parse_params(p)?;
        encode(match crate::runtime::instance_engine(p.engine).await {
            Ok(rt) => Ok(rt.pid_of(&p.name).await),
            Err(e) => Err(e),
        })
    });
    server.register("container.running", |p| async move {
        let p: ContainerRequest = parse_params(p)?;
        encode(match crate::runtime::instance_engine(p.engine).await {
            Ok(rt) => Ok(rt.running(&p.name).await),
            Err(e) => Err(e),
        })
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn demo(id: &str, workdir: &std::path::Path) -> LaunchRequest {
        LaunchRequest {
            token: uuid::Uuid::new_v4().to_string(),
            instance_id: id.into(),
            workdir: workdir.to_string_lossy().into_owned(),
            port: 25565,
            kind: LaunchKind::Process {
                command: None,
                args: vec![],
                memory_mib: 512,
            },
        }
    }

    #[tokio::test]
    async fn restoring_instance_rejects_launch_until_reservation_is_released() {
        let registry = Registry::new();
        let dir = tempfile::tempdir().unwrap();
        let restoring = registry.reserve_restore("restoring").await.unwrap();
        let err = registry
            .launch(demo("restoring", dir.path()))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("restore in progress"));
        assert!(registry.reserve_restore("restoring").await.is_err());
        assert!(registry.reserve_restore("unrelated").await.is_ok());
        drop(restoring);

        let running = registry
            .launch(demo("restoring", dir.path()))
            .await
            .unwrap();
        assert!(registry.reserve_restore("restoring").await.is_err());
        registry
            .stop(StopRequest {
                token: running.token,
                mode: StopMode::Force,
            })
            .await
            .unwrap();
        assert!(registry.reserve_restore("restoring").await.is_ok());
    }

    #[tokio::test]
    async fn lifecycle_events_commands_and_stale_tokens() {
        let registry = Registry::new();
        let dir = tempfile::tempdir().unwrap();
        let mut events = registry.subscribe();
        let first = registry
            .launch(demo("lifecycle", dir.path()))
            .await
            .unwrap();
        assert!(
            registry
                .launch(demo("lifecycle", dir.path()))
                .await
                .is_err()
        );
        registry
            .command(CommandRequest {
                token: first.token.clone(),
                command: "say batch2".into(),
            })
            .await
            .unwrap();
        let mut running = false;
        let mut command = false;
        tokio::time::timeout(Duration::from_secs(5), async {
            while !running || !command {
                let pushed = events.recv().await.unwrap();
                assert_eq!(pushed.token, first.token);
                match pushed.event {
                    InstanceEvent::StatusChanged {
                        status: InstanceStatus::Running,
                        ..
                    } => running = true,
                    InstanceEvent::Log { line, .. } if line.line.contains("batch2") => {
                        command = true
                    }
                    _ => {}
                }
            }
        })
        .await
        .unwrap();
        registry
            .stop(StopRequest {
                token: first.token.clone(),
                mode: StopMode::Graceful,
            })
            .await
            .unwrap();
        assert!(registry.status(&first.token).await.is_none());
        let second = registry
            .launch(demo("lifecycle", dir.path()))
            .await
            .unwrap();
        assert_ne!(first.token, second.token);
        assert!(
            registry
                .command(CommandRequest {
                    token: first.token.clone(),
                    command: "stop".into()
                })
                .await
                .is_err()
        );
        assert!(
            registry
                .stop(StopRequest {
                    token: first.token,
                    mode: StopMode::Force
                })
                .await
                .is_err()
        );
        assert!(registry.status(&second.token).await.is_some());
        registry
            .stop(StopRequest {
                token: second.token,
                mode: StopMode::Force,
            })
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn managed_container_matches_engine_and_name_without_host_pid() {
        use cocktail_shared::model::RuntimeKind::{Docker, Podman};
        let registry = Registry::new();
        let dir = tempfile::tempdir().unwrap();
        let first = registry.launch(demo("engine", dir.path())).await.unwrap();
        {
            let mut entries = registry.entries.lock().await;
            let entry = entries.get_mut("engine").unwrap();
            entry.engine = Docker;
            entry.info.container_name = Some("sample".into());
        }
        for (engine, name, pid, ok) in [
            (Docker, "sample", 123, true),
            (Docker, "sample", 0, true),
            (Podman, "sample", 0, false),
            (Docker, "other", 123, false),
        ] {
            let mut request = demo("engine", dir.path());
            request.kind = LaunchKind::Adopt {
                pid,
                expected_start: None,
                engine,
                container_name: Some(name.into()),
                reattached: true,
            };
            let result = registry.launch(request).await;
            assert_eq!(result.is_ok(), ok);
            if let Ok(info) = result {
                assert_eq!(info.token, first.token);
                assert_eq!(info.child_id, 0);
            }
        }
        registry
            .stop(StopRequest {
                token: first.token,
                mode: StopMode::Force,
            })
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn unconfirmed_stop_blocks_restore_and_allows_retry() {
        let registry = Registry::new();
        let mut events = registry.subscribe();
        let dir = tempfile::tempdir().unwrap();
        let first = registry.launch(demo("slow", dir.path())).await.unwrap();
        let (mut stops, original) = registry
            .entries
            .lock()
            .await
            .get_mut("slow")
            .unwrap()
            .handle
            .intercept_stops();
        let stop = |mode| {
            registry.stop(StopRequest {
                token: first.token.clone(),
                mode,
            })
        };
        // Consume a stop without confirming exit, as after an engine error.
        assert!(
            tokio::time::timeout(Duration::from_millis(50), stop(StopMode::Graceful))
                .await
                .is_err()
        );
        assert!(matches!(stops.try_recv(), Ok(StopMode::Graceful)));
        assert!(registry.reserve_restore("slow").await.is_err());
        assert_eq!(registry.lookup("slow").await.unwrap().token, first.token);
        let (a, b, ()) = tokio::join!(stop(StopMode::Force), stop(StopMode::Force), async {
            assert!(matches!(
                tokio::time::timeout(Duration::from_secs(2), stops.recv()).await,
                Ok(Some(StopMode::Force))
            ));
            assert!(stops.try_recv().is_err());
            assert!(registry.reserve_restore("slow").await.is_err());
            original.stop(StopMode::Force).await;
        });
        a.unwrap();
        b.unwrap();
        assert!(registry.reserve_restore("slow").await.is_ok());
        tokio::time::timeout(Duration::from_secs(2), async {
            while !matches!(
                events.recv().await.unwrap().event,
                InstanceEvent::StatusChanged {
                    status: InstanceStatus::Stopped,
                    ..
                }
            ) {}
        })
        .await
        .unwrap();
        assert!(events.try_recv().is_err());
    }

    #[tokio::test]
    async fn adoption_reuses_monitors_and_rejects_wrong_identity() {
        let registry = Registry::new();
        let dir = tempfile::tempdir().unwrap();
        let first = registry.launch(demo("adopt", dir.path())).await.unwrap();
        let adopt = |path: &std::path::Path, expected_start| {
            let mut request = demo("adopt", path);
            request.kind = LaunchKind::Adopt {
                pid: first.child_id,
                expected_start,
                engine: Default::default(),
                container_name: None,
                reattached: true,
            };
            request
        };
        let adopted = registry
            .launch(adopt(dir.path(), first.start_time))
            .await
            .unwrap();
        assert_eq!(
            registry
                .launch(adopt(&dir.path().join("."), first.start_time))
                .await
                .unwrap()
                .token,
            first.token
        );
        assert!(
            registry
                .launch(adopt(
                    dir.path(),
                    Some(first.start_time.unwrap_or_default() + 1)
                ))
                .await
                .is_err()
        );
        let other = tempfile::tempdir().unwrap();
        assert!(
            registry
                .launch(adopt(other.path(), first.start_time))
                .await
                .is_err()
        );
        assert_eq!(adopted.token, first.token);
        let mut wrong_engine = demo("adopt", dir.path());
        wrong_engine.kind = LaunchKind::Adopt {
            pid: first.child_id,
            expected_start: first.start_time,
            engine: cocktail_shared::model::RuntimeKind::Podman,
            container_name: None,
            reattached: true,
        };
        assert!(registry.launch(wrong_engine).await.is_err());
        let mut wrong = demo("adopt", dir.path());
        wrong.kind = LaunchKind::Adopt {
            pid: 42,
            expected_start: None,
            engine: Default::default(),
            container_name: None,
            reattached: true,
        };
        assert!(registry.launch(wrong).await.is_err());
        registry
            .stop(StopRequest {
                token: first.token,
                mode: StopMode::Force,
            })
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn failed_launch_releases_reservation_and_rpc_validates_params() {
        let registry = Registry::new();
        let dir = tempfile::tempdir().unwrap();
        let mut request = demo("retry", dir.path());
        request.kind = LaunchKind::Adopt {
            pid: 0,
            expected_start: None,
            engine: Default::default(),
            container_name: None,
            reattached: true,
        };
        assert!(registry.launch(request).await.is_err());
        let handle = registry.launch(demo("retry", dir.path())).await.unwrap();
        registry
            .stop(StopRequest {
                token: handle.token,
                mode: StopMode::Force,
            })
            .await
            .unwrap();
        let mut server = Server::new();
        register(&mut server);
        assert_eq!(
            server
                .call("process.launch", serde_json::json!({}))
                .await
                .unwrap_err()
                .code,
            -32602
        );
        assert!(
            server
                .call(
                    "process.command",
                    serde_json::json!({"token":"missing", "command":"stop"})
                )
                .await
                .is_err()
        );
    }
}
