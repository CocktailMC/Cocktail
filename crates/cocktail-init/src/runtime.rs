use std::collections::HashMap;
use std::sync::Arc;

use anyhow::{Context, Result, anyhow};
use bollard::container::LogOutput;
use bollard::exec::{CreateExecOptions, StartExecOptions, StartExecResults};
use bollard::models::{
    ContainerCreateBody, ContainerStatsResponse, HostConfig, Mount, MountType, PortBinding,
    PortMap, RestartPolicy, RestartPolicyNameEnum,
};
use bollard::query_parameters::{
    CreateContainerOptions, CreateImageOptions, InspectContainerOptions, ListImagesOptions,
    LogsOptions, RemoveContainerOptions, RemoveImageOptions, StartContainerOptions, StatsOptions,
    StopContainerOptions,
};
use bollard::{API_DEFAULT_VERSION, Docker};
use futures_util::{Stream, StreamExt};
use tokio::sync::Mutex;

use cocktail_shared::logfmt::Badge;
use cocktail_shared::logging;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ContainerEngine {
    Docker,
    Podman,
}

impl ContainerEngine {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "docker" => Some(Self::Docker),
            "podman" => Some(Self::Podman),
            _ => None,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            ContainerEngine::Docker => "docker",
            ContainerEngine::Podman => "podman",
        }
    }
}

#[derive(Debug, Clone)]
pub struct ContainerSpawnSpec {
    pub engine_restart: bool,
    pub name: String,
    pub image: String,
    pub workdir: String,
    pub command: Option<String>,
    pub args: Vec<String>,
    pub memory_mib: u32,
    pub host_port: u16,
    pub container_port: u16,
    pub cpu_limit: Option<f32>,
    pub env: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct SpawnedContainer {
    pub id: String,
    pub pid: u32,
}

#[derive(Debug, Clone)]
pub struct RuntimeStatus {
    pub available: bool,
    pub version: Option<String>,
    pub message: String,
}

#[derive(Debug, Clone)]
pub struct ImageInfo {
    pub repo_tag: String,
    pub id: String,
    pub size: String,
}

#[derive(Debug, Clone, Default)]
pub struct ContainerStats {
    pub cpu_percent: f64,
    pub memory_usage: u64,
    pub memory_limit: u64,
    pub pids: Option<u64>,
}

pub struct ContainerRuntime {
    docker: Arc<Docker>,
    pub engine: ContainerEngine,
}

/// 统一日志：容器启动失败（FAIL 徽章 + `instance`/`error` 键值对）。
fn spawn_failed(instance: &str, err: &anyhow::Error) {
    logging::emit(
        Badge::Fail,
        "cocktail-runtime",
        "runtime.spawn_failed",
        vec![
            ("instance".to_string(), instance.to_string()),
            ("error".to_string(), format!("{err:#}")),
        ],
    );
}

// Docker requires an absolute host path. canonicalize() would introduce
// a Windows verbatim prefix which Docker Desktop cannot translate.
fn mount_source(workdir: &str) -> Result<String> {
    std::path::absolute(workdir)?
        .into_os_string()
        .into_string()
        .map_err(|_| anyhow!("container mount path is not valid Unicode"))
}

#[test]
fn mount_source_resolves_relative_paths_with_spaces() {
    let resolved = mount_source("data/instances/test world").unwrap();
    let path = std::path::Path::new(&resolved);
    assert!(path.is_absolute());
    assert!(path.ends_with("data/instances/test world"));
    assert_eq!(mount_source(&resolved).unwrap(), resolved);
}

fn verify_engine<'a>(
    expected: ContainerEngine,
    names: impl Iterator<Item = &'a str>,
) -> Result<()> {
    let mut actual = None;
    for name in names {
        if name.eq_ignore_ascii_case("Podman Engine") {
            actual = Some(ContainerEngine::Podman);
            break;
        }
        if name.eq_ignore_ascii_case("Engine") {
            actual = Some(ContainerEngine::Docker);
        }
    }
    let actual = actual.ok_or_else(|| anyhow!("cannot identify {} endpoint", expected.as_str()))?;
    anyhow::ensure!(
        actual == expected,
        "requested {} but endpoint serves {}",
        expected.as_str(),
        actual.as_str()
    );
    Ok(())
}

#[test]
fn check_engine_identity_before_use() {
    use ContainerEngine::{Docker, Podman};
    for (names, expected) in [
        (vec!["Engine", "containerd"], Docker),
        (vec!["Engine", "Podman Engine"], Podman),
        (vec!["podman engine"], Podman),
    ] {
        for engine in [Docker, Podman] {
            assert_eq!(
                verify_engine(engine, names.iter().copied()).is_ok(),
                engine == expected
            );
        }
    }
    assert!(verify_engine(Docker, ["unknown"].into_iter()).is_err());
    assert!(verify_engine(Podman, std::iter::empty()).is_err());
}

impl ContainerRuntime {
    pub async fn connect(engine: ContainerEngine) -> Result<Self> {
        let docker = match engine {
            ContainerEngine::Docker => connect_docker_default()?,
            ContainerEngine::Podman => connect_podman_default()?,
        };
        // Both APIs answer ping. Podman's client defaults can even fall back
        // to the Docker socket, so check the server before caching a client.
        let version = docker
            .version()
            .await
            .with_context(|| format!("query {} version", engine.as_str()))?;
        let components = version.components.unwrap_or_default();
        verify_engine(engine, components.iter().map(|c| c.name.as_str()))?;
        Ok(Self {
            docker: Arc::new(docker),
            engine,
        })
    }

    pub async fn detect() -> Result<Self> {
        match Self::connect(ContainerEngine::Docker).await {
            Ok(rt) => Ok(rt),
            Err(docker) => Self::connect(ContainerEngine::Podman)
                .await
                .map_err(|podman| {
                    anyhow!("no container engine detected (docker: {docker:#}, podman: {podman:#})")
                }),
        }
    }

    pub async fn status(&self) -> RuntimeStatus {
        match self.docker.ping().await {
            Ok(_) => match self.docker.version().await {
                Ok(v) => RuntimeStatus {
                    available: true,
                    version: v.version,
                    message: format!("{} 运行正常", self.engine.as_str()),
                },
                Err(e) => RuntimeStatus {
                    available: false,
                    version: None,
                    message: format!("version 查询失败: {e}"),
                },
            },
            Err(e) => RuntimeStatus {
                available: false,
                version: None,
                message: format!("ping 失败: {e}"),
            },
        }
    }

    pub async fn spawn(&self, spec: ContainerSpawnSpec) -> Result<SpawnedContainer> {
        let port_key = format!("{}/tcp", spec.container_port);
        let mut port_bindings: PortMap = HashMap::new();
        if spec.host_port > 0 && spec.container_port > 0 {
            port_bindings.insert(
                port_key.clone(),
                Some(vec![PortBinding {
                    host_ip: None,
                    host_port: Some(spec.host_port.to_string()),
                }]),
            );
        }

        let mounts = vec![Mount {
            target: Some("/work".to_string()),
            source: Some(mount_source(&spec.workdir)?),
            typ: Some(MountType::BIND),
            read_only: Some(false),
            ..Default::default()
        }];

        let restart_policy = Some(RestartPolicy {
            name: Some(if spec.engine_restart {
                RestartPolicyNameEnum::UNLESS_STOPPED
            } else {
                RestartPolicyNameEnum::NO
            }),
            maximum_retry_count: None,
        });

        let host_config = HostConfig {
            port_bindings: (!port_bindings.is_empty()).then_some(port_bindings),
            mounts: Some(mounts),
            network_mode: Some("bridge".into()),
            // Podman cannot follow journald logs with the file events backend.
            // Scope the compatible driver to containers created here.
            log_config: (self.engine == ContainerEngine::Podman).then(|| {
                bollard::models::HostConfigLogConfig {
                    typ: Some("k8s-file".into()),
                    ..Default::default()
                }
            }),
            restart_policy,
            auto_remove: Some(false),
            privileged: Some(false),
            memory: (spec.memory_mib > 0).then_some((i64::from(spec.memory_mib)) * 1024 * 1024),
            nano_cpus: spec.cpu_limit.map(|c| (c * 1_000_000_000.0) as i64),
            ..Default::default()
        };

        let full_cmd = match (spec.command, spec.args.is_empty()) {
            (Some(command), _) => {
                let mut cmd = vec![command];
                cmd.extend(spec.args.iter().cloned());
                Some(cmd)
            }
            (None, false) => Some(spec.args.clone()),
            (None, true) => None,
        };

        let config = ContainerCreateBody {
            image: Some(spec.image.clone()),
            cmd: full_cmd,
            working_dir: Some("/work".into()),
            env: if spec.env.is_empty() {
                None
            } else {
                Some(spec.env.clone())
            },
            exposed_ports: (spec.host_port > 0 && spec.container_port > 0)
                .then_some(vec![port_key]),
            host_config: Some(host_config),
            attach_stdin: Some(true),
            attach_stdout: Some(false),
            attach_stderr: Some(false),
            tty: Some(false),
            // 命令通道依赖 stdin attach：容器必须保持 stdin 打开，
            // 否则 `POST /containers/{id}/attach?stdin=1` 无法写入。
            open_stdin: Some(true),
            ..Default::default()
        };

        let options = CreateContainerOptions {
            name: Some(spec.name.clone()),
            ..Default::default()
        };

        let created = self
            .docker
            .create_container(Some(options), config)
            .await
            .with_context(|| format!("create container {}", spec.name))
            .inspect_err(|e| spawn_failed(&spec.name, e))?;

        if let Err(e) = self
            .docker
            .start_container(&created.id, None::<StartContainerOptions>)
            .await
            .with_context(|| format!("start container {}", spec.name))
        {
            // A port conflict can fail after create. Do not strand a named
            // container or remove a running one if the start reply was lost.
            if let Err(err) = self.remove_stopped_unit(&created.id).await {
                tracing::warn!(error = %err, id = %created.id, "failed start cleanup");
            }
            spawn_failed(&spec.name, &e);
            return Err(e);
        }

        Ok(SpawnedContainer {
            id: created.id,
            pid: 0,
        })
    }

    /// Container PIDs belong to the engine, not the Windows host. Disable the
    /// restart policy before sending stop so Docker cannot restart a saved world.
    pub async fn stop_instance(&self, name: &str) -> Result<()> {
        let Some((id, true)) = self.inspect_unit(name).await? else {
            return Ok(());
        };
        let config = bollard::models::ContainerUpdateBody {
            restart_policy: Some(RestartPolicy {
                name: Some(RestartPolicyNameEnum::NO),
                ..Default::default()
            }),
            ..Default::default()
        };
        if let Err(e) = self.docker.update_container(&id, config).await {
            tracing::warn!(%name, error = %e, "cannot disable restart policy, using engine stop");
            return self.stop(&id, 30).await;
        }
        if let Err(e) = self.write_container_stdin(name, b"stop\n").await {
            tracing::warn!(%name, error = %e, "stdin unavailable, using engine stop");
            return self.stop(&id, 30).await;
        }
        while matches!(self.inspect_unit(&id).await?, Some((_, true))) {
            tokio::time::sleep(std::time::Duration::from_millis(250)).await;
        }
        Ok(())
    }

    pub async fn stop(&self, name: &str, timeout_secs: u64) -> Result<()> {
        let options = StopContainerOptions {
            t: Some(timeout_secs as i32),
            ..Default::default()
        };
        self.docker
            .stop_container(name, Some(options))
            .await
            .with_context(|| format!("stop container {}", name))?;
        Ok(())
    }

    pub async fn remove(&self, name: &str) -> Result<()> {
        let options = RemoveContainerOptions {
            force: true,
            ..Default::default()
        };
        self.docker
            .remove_container(name, Some(options))
            .await
            .with_context(|| format!("remove container {}", name))?;
        Ok(())
    }

    pub async fn inspect_unit(&self, name: &str) -> Result<Option<(String, bool)>> {
        let info = match self
            .docker
            .inspect_container(name, None::<InspectContainerOptions>)
            .await
        {
            Ok(info) => info,
            Err(bollard::errors::Error::DockerResponseServerError {
                status_code: 404, ..
            }) => return Ok(None),
            Err(err) => return Err(err).with_context(|| format!("inspect container {name}")),
        };
        let id = info
            .id
            .filter(|id| !id.is_empty())
            .context("missing container id")?;
        let running = info
            .state
            .and_then(|state| state.running)
            .context("missing container state")?;
        Ok(Some((id, running)))
    }

    pub async fn remove_stopped_unit(&self, id: &str) -> Result<()> {
        match self
            .docker
            .remove_container(id, None::<RemoveContainerOptions>)
            .await
        {
            Ok(())
            | Err(bollard::errors::Error::DockerResponseServerError {
                status_code: 404, ..
            }) => Ok(()),
            Err(err) => Err(err).with_context(|| format!("remove stopped container {id}")),
        }
    }

    pub async fn running(&self, name: &str) -> bool {
        matches!(self.inspect_unit(name).await, Ok(Some((_, true))))
    }

    pub async fn pid_of(&self, name: &str) -> Option<u32> {
        let info = self
            .docker
            .inspect_container(name, None::<InspectContainerOptions>)
            .await
            .ok()?;
        let pid = info.state?.pid?;
        if pid > 0 { Some(pid as u32) } else { None }
    }

    pub async fn stats(&self, name: &str) -> Result<ContainerStats> {
        let options = StatsOptions {
            stream: false,
            one_shot: true,
        };
        let mut stream = self.docker.stats(name, Some(options));
        let first = stream
            .next()
            .await
            .ok_or_else(|| anyhow!("no stats returned"))??;
        Ok(extract_stats(&first))
    }

    pub fn stats_stream(
        &self,
        name: &str,
    ) -> impl Stream<Item = Result<ContainerStats>> + Send + '_ {
        let options = StatsOptions {
            stream: true,
            one_shot: false,
        };
        self.docker
            .stats(name, Some(options))
            .map(|r| r.map_err(Into::into).map(|s| extract_stats(&s)))
    }

    pub fn logs_stream(
        &self,
        name: &str,
        tail: usize,
    ) -> impl Stream<Item = Result<Vec<u8>>> + Send + '_ {
        let options = LogsOptions {
            follow: true,
            stdout: true,
            stderr: true,
            tail: tail.to_string(),
            ..Default::default()
        };
        self.docker
            .logs(name, Some(options))
            .map(|r| r.map_err(Into::into).map(|o| log_output_bytes(&o)))
    }

    pub async fn list_images(&self) -> Result<Vec<ImageInfo>> {
        let options = ListImagesOptions {
            all: true,
            ..Default::default()
        };
        let images = self
            .docker
            .list_images(Some(options))
            .await
            .context("list images")?;
        Ok(images
            .into_iter()
            .map(|i| ImageInfo {
                repo_tag: i
                    .repo_tags
                    .first()
                    .cloned()
                    .unwrap_or_else(|| "<none>".into()),
                id: i.id,
                size: format_size(i.size),
            })
            .collect())
    }

    pub async fn ensure_image(&self, image: &str) -> Result<()> {
        // Let the engine resolve short names, additional tags and digests.
        match self.docker.inspect_image(image).await {
            Ok(_) => Ok(()),
            Err(bollard::errors::Error::DockerResponseServerError {
                status_code: 404, ..
            }) => self.pull_image(image).await,
            Err(e) => Err(e).with_context(|| format!("inspect local image {image}")),
        }
    }

    pub async fn pull_image(&self, image: &str) -> Result<()> {
        let options = CreateImageOptions {
            from_image: Some(image.to_string()),
            ..Default::default()
        };
        let mut stream = self.docker.create_image(Some(options), None, None);
        while let Some(item) = stream.next().await {
            item.context("pull image")?;
        }
        Ok(())
    }

    pub async fn remove_image(&self, name: &str) -> Result<()> {
        let options = RemoveImageOptions {
            force: true,
            ..Default::default()
        };
        self.docker
            .remove_image(name, Some(options), None)
            .await
            .with_context(|| format!("remove image {}", name))?;
        Ok(())
    }

    pub async fn exec(&self, name: &str, cmd: &[&str]) -> Result<String> {
        let config = CreateExecOptions {
            cmd: Some(cmd.iter().map(|s| s.to_string()).collect()),
            attach_stdout: Some(true),
            attach_stderr: Some(true),
            ..Default::default()
        };
        let result = self
            .docker
            .create_exec(name, config)
            .await
            .with_context(|| format!("create exec in {}", name))?;
        let start = self
            .docker
            .start_exec(&result.id, None::<StartExecOptions>)
            .await
            .with_context(|| format!("start exec {}", result.id))?;

        let mut output = String::new();
        if let StartExecResults::Attached {
            output: mut stream, ..
        } = start
        {
            while let Some(chunk) = stream.next().await {
                if let Ok(lo) = chunk {
                    output.push_str(&String::from_utf8_lossy(&log_output_bytes(&lo)));
                }
            }
        }
        Ok(output)
    }

    pub async fn write_stdin_exec(&self, name: &str, command: &str) -> Result<()> {
        let line = format!("{}\n", command);
        let config = CreateExecOptions {
            cmd: Some(vec!["sh".to_string(), "-c".into(), line]),
            attach_stdout: Some(false),
            attach_stderr: Some(false),
            ..Default::default()
        };
        let result = self
            .docker
            .create_exec(name, config)
            .await
            .with_context(|| format!("create exec for stdin in {}", name))?;
        self.docker
            .start_exec(
                &result.id,
                Some(StartExecOptions {
                    detach: true,
                    tty: false,
                    output_capacity: None,
                }),
            )
            .await
            .with_context(|| format!("start exec {}", result.id))?;
        Ok(())
    }

    pub async fn attach(&self, name: &str) -> Result<ContainerAttach> {
        use bollard::query_parameters::AttachContainerOptions;
        let options = AttachContainerOptions {
            stdin: true,
            stdout: true,
            stderr: true,
            stream: true,
            logs: false,
            ..Default::default()
        };
        let res = self
            .docker
            .attach_container(name, Some(options))
            .await
            .with_context(|| format!("attach container {}", name))?;
        Ok(ContainerAttach {
            output: res.output,
            input: Arc::new(Mutex::new(res.input)),
        })
    }

    fn attach_key(&self, name: &str) -> String {
        format!("{}:{}", self.engine.as_str(), name)
    }

    /// 取得（或建立）容器 stdin 写端。按容器名缓存，失败时不缓存。
    ///
    /// 命令通道（控制台命令 / graceful `stop`）复用同一条 attach 连接，
    /// 避免每条命令都 `docker exec` 一次。这里只缓存写端，
    /// 不缓存 attach 的 output 流，保证缓存值满足 `Send + Sync`。
    pub async fn attach_stdin(&self, name: &str) -> Result<Arc<ContainerStdin>> {
        let key = self.attach_key(name);
        let mut cache = stdin_attach_cache().lock().await;
        if let Some(existing) = cache.get(&key) {
            return Ok(Arc::clone(existing));
        }
        let stdin = Arc::new(self.open_stdin(name).await?);
        cache.insert(key, Arc::clone(&stdin));
        Ok(stdin)
    }

    /// 丢弃缓存的 stdin attach，下一次写入会重新建连。
    pub async fn forget_stdin_attach(&self, name: &str) {
        stdin_attach_cache()
            .lock()
            .await
            .remove(&self.attach_key(name));
    }

    async fn open_stdin(&self, name: &str) -> Result<ContainerStdin> {
        use bollard::query_parameters::AttachContainerOptions;
        let options = AttachContainerOptions {
            stdin: true,
            stdout: false,
            stderr: false,
            stream: true,
            logs: false,
            ..Default::default()
        };
        let res = self
            .docker
            .attach_container(name, Some(options))
            .await
            .with_context(|| format!("attach stdin to container {}", name))?;
        // output 流不参与命令通道；后台 drain 掉，避免读半边堆积/被提前丢弃。
        let mut output = res.output;
        tokio::spawn(async move { while output.next().await.is_some() {} });
        Ok(ContainerStdin {
            writer: Arc::new(Mutex::new(res.input)),
        })
    }

    /// 向容器 stdin 写入命令。连接已失效时清除缓存并重连一次后重试。
    pub async fn write_container_stdin(&self, name: &str, data: &[u8]) -> Result<()> {
        match self.write_stdin_once(name, data).await {
            Ok(()) => Ok(()),
            Err(first) => {
                self.forget_stdin_attach(name).await;
                self.write_stdin_once(name, data).await.with_context(|| {
                    format!("write stdin to container {name} (first attempt: {first:#})")
                })
            }
        }
    }

    async fn write_stdin_once(&self, name: &str, data: &[u8]) -> Result<()> {
        let stdin = self.attach_stdin(name).await?;
        stdin.write_line(data).await
    }
}

/// 容器 stdin 写端：只持有可写句柄，不持有 output 流（因此 `Send + Sync`）。
pub struct ContainerStdin {
    writer: Arc<Mutex<std::pin::Pin<Box<dyn tokio::io::AsyncWrite + Send>>>>,
}

impl ContainerStdin {
    async fn write_line(&self, data: &[u8]) -> Result<()> {
        use tokio::io::AsyncWriteExt;
        let mut writer = self.writer.lock().await;
        writer
            .write_all(data)
            .await
            .context("write container stdin")?;
        writer.flush().await.context("flush container stdin")?;
        Ok(())
    }
}

/// 全局容器 stdin attach 缓存（engine + 容器名 → stdin 写端）。
static STDIN_ATTACH_CACHE: std::sync::OnceLock<Mutex<HashMap<String, Arc<ContainerStdin>>>> =
    std::sync::OnceLock::new();

fn stdin_attach_cache() -> &'static Mutex<HashMap<String, Arc<ContainerStdin>>> {
    STDIN_ATTACH_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub struct ContainerAttach {
    pub output:
        std::pin::Pin<Box<dyn Stream<Item = Result<LogOutput, bollard::errors::Error>> + Send>>,
    pub input: Arc<Mutex<std::pin::Pin<Box<dyn tokio::io::AsyncWrite + Send>>>>,
}

impl ContainerAttach {
    pub async fn write_stdin(&self, data: &[u8]) -> Result<()> {
        use tokio::io::AsyncWriteExt;
        let mut writer = self.input.lock().await;
        writer.write_all(data).await.context("write stdin")?;
        writer.flush().await.context("flush stdin")?;
        Ok(())
    }
}

fn log_output_bytes(lo: &LogOutput) -> Vec<u8> {
    match lo {
        LogOutput::StdOut { message }
        | LogOutput::StdErr { message }
        | LogOutput::StdIn { message }
        | LogOutput::Console { message } => message.to_vec(),
    }
}

fn extract_stats(s: &ContainerStatsResponse) -> ContainerStats {
    let (cpu_percent, memory_usage, memory_limit) = extract_cpu_mem(s);
    ContainerStats {
        cpu_percent,
        memory_usage,
        memory_limit,
        pids: s.pids_stats.as_ref().and_then(|p| p.current),
    }
}

fn extract_cpu_mem(s: &ContainerStatsResponse) -> (f64, u64, u64) {
    let cpu = s.cpu_stats.as_ref();
    let mem = s.memory_stats.as_ref();
    let cpu_usage = cpu.and_then(|c| c.cpu_usage.as_ref());
    let total = cpu_usage.and_then(|u| u.total_usage).unwrap_or(0);
    let system = cpu.and_then(|c| c.system_cpu_usage).unwrap_or(0);
    let mem_usage = mem.and_then(|m| m.usage).unwrap_or(0);
    let mem_limit = mem.and_then(|m| m.limit).unwrap_or(0);
    let cpu_percent = if system > 0 {
        (total as f64 / system as f64) * 100.0
    } else {
        0.0
    };
    (cpu_percent, mem_usage, mem_limit)
}

fn format_size(bytes: i64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.2} MB", b / MB)
    } else if b >= KB {
        format!("{:.2} KB", b / KB)
    } else {
        format!("{} B", bytes)
    }
}

fn connect_docker_default() -> Result<Docker> {
    if let Ok(host) = std::env::var("DOCKER_HOST") {
        return Docker::connect_with_local(&host, 120, API_DEFAULT_VERSION)
            .context("connect docker via DOCKER_HOST");
    }
    Docker::connect_with_local_defaults().context("connect docker defaults")
}

#[cfg(unix)]
fn connect_podman_default() -> Result<Docker> {
    let xdg = std::env::var("XDG_RUNTIME_DIR").unwrap_or_default();
    let candidates = [
        format!("{}/podman/podman.sock", xdg),
        "/run/podman/podman.sock".to_string(),
        "/var/run/podman/podman.sock".to_string(),
    ];
    for path in candidates {
        if std::path::Path::new(&path).exists() {
            return Docker::connect_with_local(
                &format!("unix://{}", path),
                120,
                API_DEFAULT_VERSION,
            )
            .with_context(|| format!("connect podman at {}", path));
        }
    }
    Docker::connect_with_podman_defaults().context("connect podman defaults")
}

#[cfg(not(unix))]
fn connect_podman_default() -> Result<Docker> {
    let candidates = [
        "npipe:////./pipe/podman",
        "npipe:////./pipe/podman-machine-default",
    ];
    for path in candidates {
        if let Ok(d) = Docker::connect_with_local(path, 120, API_DEFAULT_VERSION) {
            return Ok(d);
        }
    }
    Err(anyhow!("no podman socket found"))
}

static GLOBAL_RUNTIME: tokio::sync::OnceCell<Arc<ContainerRuntime>> =
    tokio::sync::OnceCell::const_new();

static ENGINE_RUNTIMES: std::sync::OnceLock<
    Mutex<HashMap<ContainerEngine, Arc<ContainerRuntime>>>,
> = std::sync::OnceLock::new();

pub fn set_runtime(rt: ContainerRuntime) {
    let _ = GLOBAL_RUNTIME.set(Arc::new(rt));
}

pub fn runtime() -> Option<Arc<ContainerRuntime>> {
    GLOBAL_RUNTIME.get().cloned()
}

pub async fn require_runtime() -> Result<Arc<ContainerRuntime>> {
    // Docker Desktop can start after init. Only cache successful connections.
    GLOBAL_RUNTIME
        .get_or_try_init(|| async { ContainerRuntime::detect().await.map(Arc::new) })
        .await
        .cloned()
}

/// 按用户选择的引擎连接（docker/podman），每个引擎独立缓存。
pub async fn instance_engine(
    kind: cocktail_shared::model::RuntimeKind,
) -> Result<Arc<ContainerRuntime>> {
    use cocktail_shared::model::RuntimeKind;
    match kind {
        RuntimeKind::Docker => require_engine("docker").await,
        RuntimeKind::Podman => require_engine("podman").await,
        RuntimeKind::Process => anyhow::bail!("container engine required"),
    }
}

pub async fn require_engine(raw: &str) -> Result<Arc<ContainerRuntime>> {
    let engine =
        ContainerEngine::parse(raw).ok_or_else(|| anyhow!("unknown container engine: {raw}"))?;
    let cache = ENGINE_RUNTIMES.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(existing) = cache.lock().await.get(&engine).cloned() {
        return Ok(existing);
    }
    let rt = Arc::new(ContainerRuntime::connect(engine).await?);
    cache.lock().await.insert(engine, Arc::clone(&rt));
    Ok(rt)
}
