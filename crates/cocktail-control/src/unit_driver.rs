//! P3a：通用 Unit 的 process / container Driver。
//!
//! Driver 负责把 `driver_spec` 解释成 runtime 的 `process.*` / `container.*`
//! 调用，并把观测状态写回 `unit_state` / `unit_instances`。核心（Unit
//! Manager/Job/Scheduler）不知道镜像、命令、端口，只调用这里。
//!
//! - `kind=service, driver=process`：command/args/workdir/port
//! - `kind=container, driver=container`：engine=docker|podman + image
//!
//! 平台语义（P3a 修补后）：
//! - 传给 runtime 的 instance_id 先做路径安全编码（[`safe_instance_id`]），
//!   Windows 上不会因为 `unit:<uuid>` 里的 `:` 生成非法日志路径；
//! - 停止/删除默认 Graceful（可配 `stop_mode=force` + `grace_secs`）；
//! - 启动前做端口占用预检，启动后做 TCP readiness 探针，未就绪不写 healthy；
//! - reconcile 按 `UnitSpec.restart.policy` 做指数退避重启，attempts 记在
//!   进程内 map（`unit_state` 表没有 attempts 列且 db.rs 不在改动范围）。

use std::collections::HashMap;
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use chrono::Utc;
use cocktail_shared::model::{InstanceEvent, LogLine};
use cocktail_shared::runtime::{LaunchKind, StopMode, unit_container_name};
use cocktail_unit::{DesiredState, UnitKind, UnitSpec};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::db::TryConn;
use crate::instance::process;
use crate::state::SharedState;
use crate::units;

const DEFAULT_GRACE_SECS: u64 = 30;
const READY_TIMEOUT: Duration = Duration::from_secs(5);
const READY_INTERVAL: Duration = Duration::from_millis(200);
/// 单个 rest 周期里最多重启次数（即使 spec 写得更大也封顶 5，见任务 B-05）。
const MAX_RESTARTS: u32 = 5;

fn default_grace_secs() -> u64 {
    DEFAULT_GRACE_SECS
}

#[derive(Clone, Debug, Deserialize)]
pub struct ProcessSpec {
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub workdir: Option<String>,
    #[serde(default)]
    pub port: u16,
    /// `graceful`（默认）或 `force`。graceful 会先请求运行时优雅停止，
    /// 超过 `grace_secs` 仍未退出则由 control 补发 force（B-02）。
    #[serde(default)]
    pub stop_mode: Option<String>,
    #[serde(default = "default_grace_secs")]
    pub grace_secs: u64,
}

#[derive(Clone, Debug, Deserialize)]
pub struct ContainerSpec {
    pub image: String,
    #[serde(default)]
    pub command: Option<String>,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub workdir: Option<String>,
    #[serde(default)]
    pub port: u16,
    #[serde(default)]
    pub container_port: u16,
    #[serde(default)]
    pub memory_mib: u32,
    #[serde(default)]
    pub cpu_limit: Option<f32>,
    pub engine: String,
    #[serde(default)]
    pub env: std::collections::BTreeMap<String, String>,
    /// 契约字段。容器停止细节由 cocktail-init `container.unit_stop`
    /// 决定（当前 stop+remove，内部 5s），control 侧只记录/校验，
    /// 暂不下发（init_client 不在本区改动范围）。
    #[serde(default)]
    pub stop_mode: Option<String>,
    #[serde(default = "default_grace_secs")]
    pub grace_secs: u64,
}

fn resolve_stop_mode(raw: Option<&str>) -> anyhow::Result<StopMode> {
    let Some(raw) = raw.map(str::trim).filter(|raw| !raw.is_empty()) else {
        return Ok(StopMode::Graceful);
    };
    match raw.to_ascii_lowercase().as_str() {
        "graceful" => Ok(StopMode::Graceful),
        "force" => Ok(StopMode::Force),
        other => anyhow::bail!("stop_mode must be \"graceful\" or \"force\", got {other}"),
    }
}

fn validate_stop_fields(stop_mode: Option<&str>, grace_secs: u64) -> anyhow::Result<()> {
    resolve_stop_mode(stop_mode)?;
    anyhow::ensure!(
        (1..=3600).contains(&grace_secs),
        "grace_secs must be within 1..=3600"
    );
    Ok(())
}

impl ProcessSpec {
    fn resolved_stop_mode(&self) -> anyhow::Result<StopMode> {
        resolve_stop_mode(self.stop_mode.as_deref())
    }

    fn grace_secs(&self) -> u64 {
        self.grace_secs.clamp(1, 3600)
    }
}

impl ContainerSpec {
    fn resolved_stop_mode(&self) -> anyhow::Result<StopMode> {
        resolve_stop_mode(self.stop_mode.as_deref())
    }

    fn grace_secs(&self) -> u64 {
        self.grace_secs.clamp(1, 3600)
    }
}

/// 把 Unit ID（`unit:<uuid>`）编码成路径安全的 runtime instance_id。
///
/// runtime 会用 instance_id 生成 `data/logs/<id>.console.log`；Windows 上
/// `:` 是非法文件名字符，因此这里只保留 `[A-Za-z0-9._-]`，并把通用 Unit
/// 前缀映射为 `unit-`。DB / `unit_runtime` / find 逻辑仍使用原始 Unit ID。
pub fn safe_instance_id(unit_id: &str) -> String {
    let body = unit_id
        .strip_prefix(units::GENERIC_PREFIX)
        .unwrap_or(unit_id);
    let mut safe: String = body
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '-'
            }
        })
        .collect();
    safe = safe.trim_matches('-').to_string();
    if safe.is_empty() {
        safe.push_str("unit");
    }
    safe.truncate(96);
    format!("unit-{safe}")
}

#[derive(Clone, Debug)]
enum DriverConfig {
    Process(ProcessSpec),
    Container(ContainerSpec),
}

#[derive(Debug, Deserialize)]
struct ContainerStatus {
    #[allow(dead_code)]
    name: String,
    #[allow(dead_code)]
    engine: String,
    #[serde(default)]
    exists: bool,
    running: bool,
    pid: u32,
}

fn parse_config(spec: &UnitSpec) -> anyhow::Result<DriverConfig> {
    match spec.driver.as_str() {
        "process" => Ok(DriverConfig::Process(
            serde_json::from_value(spec.driver_spec.clone())
                .map_err(|e| anyhow::anyhow!("invalid process driver_spec: {e}"))?,
        )),
        "container" => Ok(DriverConfig::Container(
            serde_json::from_value(spec.driver_spec.clone())
                .map_err(|e| anyhow::anyhow!("invalid container driver_spec: {e}"))?,
        )),
        other => anyhow::bail!("unsupported driver: {other}"),
    }
}

pub fn validate_spec(spec: &UnitSpec) -> anyhow::Result<()> {
    spec.validate_core().map_err(anyhow::Error::msg)?;
    if let Some(node) = spec.placement.node.as_deref() {
        anyhow::ensure!(
            cocktail_shared::model::is_local_node(node),
            "P3a only supports local placement"
        );
    }
    match spec.driver.as_str() {
        "process" => {
            anyhow::ensure!(
                spec.kind == UnitKind::Service,
                "process driver requires kind=service"
            );
            let cfg: ProcessSpec = serde_json::from_value(spec.driver_spec.clone())
                .map_err(|e| anyhow::anyhow!("invalid process driver_spec: {e}"))?;
            anyhow::ensure!(!cfg.command.trim().is_empty(), "command is required");
            validate_stop_fields(cfg.stop_mode.as_deref(), cfg.grace_secs)?;
        }
        "container" => {
            anyhow::ensure!(
                spec.kind == UnitKind::Container,
                "container driver requires kind=container"
            );
            let cfg: ContainerSpec = serde_json::from_value(spec.driver_spec.clone())
                .map_err(|e| anyhow::anyhow!("invalid container driver_spec: {e}"))?;
            anyhow::ensure!(!cfg.image.trim().is_empty(), "image is required");
            anyhow::ensure!(
                matches!(
                    cfg.engine.trim().to_ascii_lowercase().as_str(),
                    "docker" | "podman"
                ),
                "engine must be docker or podman"
            );
            validate_stop_fields(cfg.stop_mode.as_deref(), cfg.grace_secs)?;
        }
        other => anyhow::bail!("unsupported driver: {other}"),
    }
    Ok(())
}

fn load_spec(
    state: &SharedState,
    id: &str,
) -> anyhow::Result<(units::UnitView, UnitSpec, DriverConfig)> {
    let conn = state.db.try_conn().map_err(anyhow::Error::from)?;
    let unit = units::get(&conn, id)?.ok_or_else(|| anyhow::anyhow!("unit not found"))?;
    anyhow::ensure!(units::is_generic(id), "unit {id} is not a generic unit");
    let spec = units::generic_spec(&unit)?;
    validate_spec(&spec)?;
    let cfg = parse_config(&spec)?;
    Ok((unit, spec, cfg))
}

fn workdir_for(id: &str, explicit: Option<&str>) -> String {
    if let Some(raw) = explicit.map(str::trim).filter(|s| !s.is_empty()) {
        return raw.to_string();
    }
    let safe: String = id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    cocktail_shared::paths::data_dir()
        .join("units")
        .join(safe)
        .to_string_lossy()
        .replace('\\', "/")
}

fn discard_events() -> tokio::sync::broadcast::Sender<InstanceEvent> {
    tokio::sync::broadcast::channel(16).0
}

fn observe(
    state: &SharedState,
    unit: &units::UnitView,
    active: &str,
    sub: &str,
    healthy: Option<bool>,
    pid: Option<u32>,
    error: Option<&str>,
) {
    if let Err(e) = record_observation(state, unit, active, sub, healthy, pid, error) {
        tracing::warn!(error = %e, unit = %unit.id, "failed to persist unit observation");
    }
}

fn record_observation(
    state: &SharedState,
    unit: &units::UnitView,
    active: &str,
    sub: &str,
    healthy: Option<bool>,
    pid: Option<u32>,
    error: Option<&str>,
) -> anyhow::Result<()> {
    let mut conn = state.db.try_conn()?;
    units::set_observed(&mut conn, unit, active, sub, healthy, pid, None, error)
}

/// 把 Unit 的关键状态转换发布到实时事件流（B-08 可观测性出口）。
///
/// 复用 `InstanceEvent::Log` 形状：events WS 会把它推给前端，`apply_event`
/// 对未知 instance_id 的 Log 不做任何状态修改（只进 log_buffers），不会污染
/// Minecraft 实例状态机。
fn emit_unit_event(state: &SharedState, id: &str, line: impl Into<String>) {
    state.publish(InstanceEvent::Log {
        instance_id: id.to_string(),
        line: LogLine {
            ts: Utc::now(),
            stream: "unit".into(),
            line: line.into(),
        },
    });
}

/// 启动前端口预检：本地 port 已被占用则直接失败，避免"启动成功但端口冲突"。
fn ensure_port_free(port: u16) -> anyhow::Result<()> {
    if port == 0 {
        return Ok(());
    }
    match TcpListener::bind(("127.0.0.1", port)) {
        Ok(listener) => {
            drop(listener);
            Ok(())
        }
        Err(e) => anyhow::bail!("port {port} is already in use: {e}"),
    }
}

// Docker Desktop publishes a wildcard port. Windows may reject a loopback
// bind after a probe closes even though the Docker listener is already gone.
async fn ensure_container_port_free(port: u16) -> anyhow::Result<()> {
    #[cfg(windows)]
    if port != 0 {
        // Desktop can retain a listener briefly after container removal.
        // TIME_WAIT and other closing states no longer own a listening port.
        for _ in 0..10 {
            if !cocktail_shared::winnet::sockets_on_port(port)
                .iter()
                .any(|s| s.listen)
            {
                return Ok(());
            }
            tokio::time::sleep(READY_INTERVAL).await;
        }
    }
    ensure_port_free(port)
}

/// 最小 readiness 探针：TCP connect 成功即认为就绪（最多 5s，200ms 间隔）。
async fn wait_port_ready(port: u16) -> anyhow::Result<()> {
    if port == 0 {
        return Ok(());
    }
    let deadline = Instant::now() + READY_TIMEOUT;
    loop {
        if tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .is_ok()
        {
            return Ok(());
        }
        if Instant::now() >= deadline {
            anyhow::bail!(
                "readiness probe failed: 127.0.0.1:{port} not accepting connections after {}s",
                READY_TIMEOUT.as_secs()
            );
        }
        tokio::time::sleep(READY_INTERVAL).await;
    }
}

/// process Driver 的停止：按配置选择 Graceful/Force；Graceful 超过 grace_secs
/// 仍未退出时补发一次 Force（B-02）。`grace_secs` 是 control 侧等待预算，
/// cocktail-init 内部自己的优雅超时暂不改动（非本区写作用域），所以 control
/// 侧多留 5s 余量，避免和 init 的 force 抢跑。
async fn stop_process_handle(
    handle: &process::ProcessHandle,
    mode: StopMode,
    grace_secs: u64,
) -> anyhow::Result<()> {
    match mode {
        StopMode::Force => handle.stop(StopMode::Force).await,
        StopMode::Graceful => {
            let budget = Duration::from_secs(grace_secs.clamp(1, 3600).saturating_add(5));
            match tokio::time::timeout(budget, handle.stop(StopMode::Graceful)).await {
                Ok(result) => result,
                Err(_) => {
                    tracing::warn!(grace_secs, "graceful stop timed out; escalating to force");
                    handle.stop(StopMode::Force).await
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// 重启退避（B-05）
// ---------------------------------------------------------------------------

#[derive(Default)]
struct RestartTracker {
    attempts: u32,
    next_at: Option<Instant>,
    exhausted: bool,
    reported: bool,
    /// 本轮"启动成功后持续健康"的起点；用于判断是否已稳定到可以清零 attempts。
    active_since: Option<Instant>,
}

static RESTARTS: Mutex<Option<HashMap<String, RestartTracker>>> = Mutex::new(None);

enum RestartDecision {
    /// 立即尝试第 `attempt` 次重启（`max` 为上限）。
    Go { attempt: u32, max: u32 },
    /// 仍在退避窗口内，等待下一轮 reconcile。
    Wait {
        next_in_secs: u64,
        attempt: u32,
        max: u32,
    },
    /// 不再重启：policy=never 或 attempts 已耗尽。
    Stop {
        attempts: u32,
        max: u32,
        why: &'static str,
        /// 第一次进入 exhausted 时为 true，用于只发一次事件/审计。
        notify: bool,
    },
}

fn with_trackers<R>(f: impl FnOnce(&mut HashMap<String, RestartTracker>) -> R) -> R {
    let mut guard = RESTARTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    f(guard.get_or_insert_with(HashMap::new))
}

fn restart_backoff(attempt: u32) -> Duration {
    // 2s, 4s, 8s, 16s, 32s, 60s（封顶）。
    let secs = 2u64.saturating_pow(attempt.min(10)).min(60);
    Duration::from_secs(secs)
}

fn restart_decision(id: &str, policy: &str, max_attempts: u32) -> RestartDecision {
    let max = max_attempts.clamp(1, MAX_RESTARTS);
    if policy.eq_ignore_ascii_case("never") {
        return RestartDecision::Stop {
            attempts: 0,
            max,
            why: "restart policy is never",
            notify: false,
        };
    }
    with_trackers(|trackers| {
        let tracker = trackers.entry(id.to_string()).or_default();
        if tracker.exhausted || tracker.attempts >= max {
            let notify = !tracker.reported;
            tracker.exhausted = true;
            tracker.reported = true;
            return RestartDecision::Stop {
                attempts: tracker.attempts,
                max,
                why: "restart attempts exhausted",
                notify,
            };
        }
        let now = Instant::now();
        if let Some(next_at) = tracker.next_at
            && now < next_at
        {
            return RestartDecision::Wait {
                next_in_secs: next_at.saturating_duration_since(now).as_secs().max(1),
                attempt: tracker.attempts,
                max,
            };
        }
        tracker.attempts += 1;
        tracker.next_at = Some(now + restart_backoff(tracker.attempts));
        // 该进程/容器已经不是健康运行状态，稳定计时重新开始。
        tracker.active_since = None;
        RestartDecision::Go {
            attempt: tracker.attempts,
            max,
        }
    })
}

fn clear_restart(id: &str) {
    with_trackers(|trackers| {
        trackers.remove(id);
    });
}

/// 连续稳定存活多久后才清零重启计数。
const RESTART_STABLE_WINDOW: Duration = Duration::from_secs(60);

/// 观测到 Unit 处于 active/healthy 时调用。
///
/// 只有连续稳定存活超过 `RESTART_STABLE_WINDOW` 才清除重启计数；
/// 仅仅"这次启动成功"不能清零——否则"启动几秒就崩"的崩溃循环会在每次成功
/// 启动后重置 attempts，指数退避与封顶 5 次永远不会生效。
fn note_active_at(id: &str, now: Instant) {
    with_trackers(|trackers| {
        let Some(tracker) = trackers.get_mut(id) else {
            return;
        };
        let since = *tracker.active_since.get_or_insert(now);
        if now.saturating_duration_since(since) >= RESTART_STABLE_WINDOW {
            trackers.remove(id);
        }
    });
}

fn note_active(id: &str) {
    note_active_at(id, Instant::now());
}

async fn adopt_existing(
    state: &SharedState,
    unit: &units::UnitView,
    cfg: &ProcessSpec,
    workdir: &str,
) -> anyhow::Result<Option<Arc<process::ProcessHandle>>> {
    // runtime 侧登记的是路径安全的 instance_id（B-01），DB 侧仍用原 Unit ID。
    let runtime_id = safe_instance_id(&unit.id);
    if let Some(info) = process::lookup(&runtime_id).await? {
        let handle = process::adopt_running(
            runtime_id,
            info.child_id,
            info.start_time,
            workdir.to_string(),
            discard_events(),
            None,
            true,
            cfg.port,
        )
        .await?;
        let handle = Arc::new(handle);
        state
            .unit_runtime
            .write()
            .await
            .insert(unit.id.clone(), Arc::clone(&handle));
        return Ok(Some(handle));
    }

    let last_pid = unit.instances.first().and_then(|row| row.pid);
    if let Some(pid) = last_pid
        && process::pid_is_alive(pid).await?
        && process::process_matches(pid, None, workdir).await?
    {
        let handle = process::adopt_running(
            safe_instance_id(&unit.id),
            pid,
            None,
            workdir.to_string(),
            discard_events(),
            None,
            true,
            cfg.port,
        )
        .await?;
        let handle = Arc::new(handle);
        state
            .unit_runtime
            .write()
            .await
            .insert(unit.id.clone(), Arc::clone(&handle));
        return Ok(Some(handle));
    }
    Ok(None)
}

pub async fn apply_desired(
    state: &SharedState,
    id: &str,
    desired: DesiredState,
    expected: Option<u64>,
) -> anyhow::Result<()> {
    let _lifecycle = state.lifecycle_lock(id).lock_owned().await;
    apply_desired_locked(state, id, desired, expected).await
}

pub(crate) async fn apply_desired_locked(
    state: &SharedState,
    id: &str,
    desired: DesiredState,
    expected: Option<u64>,
) -> anyhow::Result<()> {
    crate::jobs::ensure_not_interrupted()?;
    let (mut unit, _spec, cfg) = load_spec(state, id)?;
    if let Some(generation) = expected {
        anyhow::ensure!(
            units::target_generation(&unit, desired) == generation,
            "unit {id} changed before dispatch"
        );
    }
    // 显式 activate（API/Job/人工操作）重新获得完整的重启尝试预算；
    // reconcile 内部的重启直接调 activate_process，不会经过这里，因而保留计数。
    if desired == DesiredState::Active {
        clear_restart(id);
    }
    {
        let conn = state.db.try_conn()?;
        units::set_desired(&conn, &mut unit, desired)?;
    }
    match (desired, cfg) {
        (DesiredState::Active, DriverConfig::Process(cfg)) => {
            activate_process(state, id, &unit, &cfg).await
        }
        (DesiredState::Active, DriverConfig::Container(cfg)) => {
            activate_container(state, id, &unit, &cfg).await
        }
        (DesiredState::Inactive, DriverConfig::Process(cfg)) => {
            deactivate_process(state, id, &unit, &cfg).await
        }
        (DesiredState::Inactive, DriverConfig::Container(cfg)) => {
            deactivate_container(state, id, &unit, &cfg).await
        }
    }
}

async fn activate_process(
    state: &SharedState,
    id: &str,
    unit: &units::UnitView,
    cfg: &ProcessSpec,
) -> anyhow::Result<()> {
    let workdir = workdir_for(id, cfg.workdir.as_deref());
    std::fs::create_dir_all(&workdir)?;

    let existing = { state.unit_runtime.read().await.get(id).cloned() };
    if let Some(handle) = existing {
        if handle.available().await {
            record_observation(
                state,
                unit,
                "active",
                "running",
                Some(true),
                Some(handle.child_id),
                None,
            )?;
            note_active(id);
            return Ok(());
        }
        state.unit_runtime.write().await.remove(id);
    }

    if let Some(handle) = adopt_existing(state, unit, cfg, &workdir).await? {
        record_observation(
            state,
            unit,
            "active",
            "running",
            Some(true),
            Some(handle.child_id),
            None,
        )?;
        note_active(id);
        return Ok(());
    }

    // B-04：launch 前做本地端口占用预检，冲突直接失败（不写 healthy）。
    if let Err(e) = ensure_port_free(cfg.port) {
        observe(
            state,
            unit,
            "failed",
            "start",
            Some(false),
            None,
            Some(&e.to_string()),
        );
        emit_unit_event(state, id, format!("[start] port precheck failed: {e}"));
        return Err(e);
    }

    record_observation(state, unit, "activating", "start", None, None, None)?;
    let runtime_id = safe_instance_id(id);
    let launched = process::launch(
        runtime_id,
        workdir,
        cfg.port,
        LaunchKind::Process {
            command: Some(cfg.command.clone()),
            args: cfg.args.clone(),
            memory_mib: 0,
        },
        discard_events(),
    )
    .await;

    match launched {
        Ok(handle) => {
            let pid = handle.child_id;
            // B-04：有 port 时做 TCP readiness 探针，未就绪不写 active/healthy。
            if let Err(e) = wait_port_ready(cfg.port).await {
                let _ = handle.stop(StopMode::Force).await;
                observe(
                    state,
                    unit,
                    "failed",
                    "start",
                    Some(false),
                    Some(pid),
                    Some(&e.to_string()),
                );
                emit_unit_event(state, id, format!("[start] readiness failed: {e}"));
                return Err(e);
            }
            state
                .unit_runtime
                .write()
                .await
                .insert(id.to_string(), Arc::new(handle));
            record_observation(
                state,
                unit,
                "active",
                "running",
                Some(true),
                Some(pid),
                None,
            )?;
            note_active(id);
            Ok(())
        }
        Err(e) => {
            observe(
                state,
                unit,
                "failed",
                "start",
                Some(false),
                None,
                Some(&e.to_string()),
            );
            emit_unit_event(state, id, format!("[start] launch failed: {e}"));
            Err(e)
        }
    }
}

async fn activate_container(
    state: &SharedState,
    id: &str,
    unit: &units::UnitView,
    cfg: &ContainerSpec,
) -> anyhow::Result<()> {
    let workdir = workdir_for(id, cfg.workdir.as_deref());
    std::fs::create_dir_all(&workdir)?;
    let name = unit_container_name(id);
    let container_port = if cfg.container_port == 0 {
        cfg.port
    } else {
        cfg.container_port
    };
    let env: Vec<String> = cfg.env.iter().map(|(k, v)| format!("{k}={v}")).collect();

    // B-04：host 端口预检；容器端口映射冲突应在 docker 侧之前暴露。
    if let Err(e) = ensure_container_port_free(cfg.port).await {
        observe(
            state,
            unit,
            "failed",
            "start",
            Some(false),
            None,
            Some(&e.to_string()),
        );
        emit_unit_event(state, id, format!("[start] port precheck failed: {e}"));
        return Err(e);
    }

    record_observation(state, unit, "activating", "start", None, None, None)?;
    let result: anyhow::Result<ContainerStatus> = async {
        let value = crate::init_call(
            "container.unit_spawn",
            json!({
                "unit_id": id,
                "engine": cfg.engine,
                "image": cfg.image,
                "command": cfg.command,
                "args": cfg.args,
                "workdir": workdir,
                "host_port": cfg.port,
                "container_port": container_port,
                "memory_mib": cfg.memory_mib,
                "cpu_limit": cfg.cpu_limit,
                "env": env,
            }),
        )
        .await?;
        serde_json::from_value(value).map_err(Into::into)
    }
    .await;

    match result {
        Ok(status) if status.running => {
            if let Err(e) = wait_port_ready(cfg.port).await {
                let _ = crate::init_call(
                    "container.unit_stop",
                    json!({"engine": cfg.engine, "name": name}),
                )
                .await;
                observe(
                    state,
                    unit,
                    "failed",
                    "start",
                    Some(false),
                    Some(status.pid),
                    Some(&e.to_string()),
                );
                emit_unit_event(state, id, format!("[start] readiness failed: {e}"));
                return Err(e);
            }
            record_observation(
                state,
                unit,
                "active",
                "running",
                Some(true),
                Some(status.pid),
                None,
            )?;
            note_active(id);
            Ok(())
        }
        Ok(_) => {
            observe(
                state,
                unit,
                "failed",
                "start",
                Some(false),
                None,
                Some("container did not stay running"),
            );
            emit_unit_event(state, id, "[start] container exited immediately");
            anyhow::bail!("container {name} exited immediately")
        }
        Err(e) => {
            observe(
                state,
                unit,
                "failed",
                "start",
                Some(false),
                None,
                Some(&e.to_string()),
            );
            emit_unit_event(state, id, format!("[start] container spawn failed: {e}"));
            Err(e)
        }
    }
}

pub async fn deactivate(state: &SharedState, id: &str) -> anyhow::Result<()> {
    apply_desired(state, id, DesiredState::Inactive, None).await
}

async fn forget_handle(state: &SharedState, id: &str, handle: &Arc<process::ProcessHandle>) {
    let mut handles = state.unit_runtime.write().await;
    if handles
        .get(id)
        .is_some_and(|current| Arc::ptr_eq(current, handle))
    {
        handles.remove(id);
    }
}

async fn deactivate_process(
    state: &SharedState,
    id: &str,
    unit: &units::UnitView,
    cfg: &ProcessSpec,
) -> anyhow::Result<()> {
    let workdir = workdir_for(id, cfg.workdir.as_deref());
    let mode = cfg.resolved_stop_mode()?;
    let mut handle = state.unit_runtime.read().await.get(id).cloned();
    if handle.is_none() {
        handle = adopt_existing(state, unit, cfg, &workdir).await?;
    }
    if let Some(handle) = handle {
        let pid = handle.child_id;
        if let Err(e) = stop_process_handle(&handle, mode, cfg.grace_secs()).await {
            // B-03：停止失败保留 failed + last_error，不把期望状态伪装成已停止。
            observe(
                state,
                unit,
                "failed",
                "stop",
                Some(false),
                Some(pid),
                Some(&e.to_string()),
            );
            emit_unit_event(state, id, format!("[stop] failed: {e}"));
            return Err(e);
        }
        forget_handle(state, id, &handle).await;
    }
    record_observation(state, unit, "inactive", "dead", None, None, None)?;
    clear_restart(id);
    emit_unit_event(state, id, "[stop] inactive");
    Ok(())
}

async fn deactivate_container(
    state: &SharedState,
    id: &str,
    unit: &units::UnitView,
    cfg: &ContainerSpec,
) -> anyhow::Result<()> {
    let name = unit_container_name(id);
    // stop_mode/grace_secs 先做校验：当前 cocktail-init 的 unit_stop 固定
    // stop+remove，不下发模式；保留字段语义供后续 init 支持（B-02 限制）。
    let _mode = cfg.resolved_stop_mode()?;
    let _grace = cfg.grace_secs();
    let result = crate::init_call(
        "container.unit_stop",
        json!({"engine": cfg.engine, "name": name}),
    )
    .await;
    match result {
        Ok(_) => {
            record_observation(state, unit, "inactive", "dead", None, None, None)?;
            clear_restart(id);
            emit_unit_event(state, id, "[stop] inactive");
            Ok(())
        }
        Err(e) => {
            // B-03：容器 stop 失败不能吞掉——容器可能仍在运行并占端口。
            observe(
                state,
                unit,
                "failed",
                "stop",
                Some(false),
                None,
                Some(&e.to_string()),
            );
            emit_unit_event(state, id, format!("[stop] container stop failed: {e}"));
            Err(e)
        }
    }
}

async fn container_status(id: &str, cfg: &ContainerSpec) -> anyhow::Result<ContainerStatus> {
    let name = unit_container_name(id);
    let value = crate::init_call(
        "container.unit_status",
        json!({"engine": cfg.engine, "name": name}),
    )
    .await?;
    serde_json::from_value(value).map_err(Into::into)
}

/// reconcile：reattach + desired 对齐 + 按 `UnitSpec.restart` 指数退避拉起（B-05）。
pub async fn reconcile(state: &SharedState) {
    let units = {
        let Ok(conn) = state.db.try_conn() else {
            return;
        };
        match units::generic_units(&conn) {
            Ok(units) => units,
            Err(e) => {
                tracing::warn!(error = %e, "unit reconcile: load failed");
                return;
            }
        }
    };

    for unit in units {
        // A busy unit must not prevent reconciliation of other units.
        let Ok(_lifecycle) = state.lifecycle_lock(&unit.id).try_lock_owned() else {
            continue;
        };
        let unit = {
            let Ok(conn) = state.db.try_conn() else {
                continue;
            };
            let Ok(Some(current)) = units::get(&conn, &unit.id) else {
                continue;
            };
            current
        };
        let Ok(spec) = units::generic_spec(&unit) else {
            continue;
        };
        if let Some(node) = unit.node_id.as_deref()
            && !cocktail_shared::model::is_local_node(node)
        {
            continue;
        }
        match parse_config(&spec) {
            Ok(DriverConfig::Process(cfg)) => {
                reconcile_process(state, &unit, &spec.restart, &cfg).await
            }
            Ok(DriverConfig::Container(cfg)) => {
                reconcile_container(state, &unit, &spec.restart, &cfg).await
            }
            Err(_) => {}
        }
    }
}

/// 退避决策的落库/告警部分；`reason` 用于 last_error/事件。
#[allow(clippy::too_many_arguments)]
fn apply_restart_decision(
    state: &SharedState,
    unit: &units::UnitView,
    restart: &cocktail_unit::RestartSpec,
    driver: &str,
    reason: &str,
    decision: RestartDecision,
) -> bool {
    match decision {
        RestartDecision::Go { attempt, max } => {
            let message = format!(
                "{reason}; restart attempt {attempt}/{max} scheduled ({driver}, backoff {}s)",
                restart_backoff(attempt).as_secs()
            );
            observe(
                state,
                unit,
                "activating",
                "backoff",
                None,
                None,
                Some(&message),
            );
            emit_unit_event(state, &unit.id, format!("[restart] {message}"));
            crate::util::audit(
                "unit.restart",
                Some(&unit.id),
                json!({
                    "unit_id": unit.id,
                    "driver": driver,
                    "attempt": attempt,
                    "max_attempts": max,
                    "reason": reason,
                }),
                "reconcile",
            );
            true
        }
        RestartDecision::Wait {
            next_in_secs,
            attempt,
            max,
        } => {
            observe(
                state,
                unit,
                "activating",
                "backoff",
                None,
                None,
                Some(&format!(
                    "{reason}; restart {attempt}/{max} not yet due, retrying in {next_in_secs}s"
                )),
            );
            false
        }
        RestartDecision::Stop {
            attempts,
            max,
            why,
            notify,
        } => {
            let message = format!(
                "{reason}; {why} ({attempts}/{max}, policy={})",
                restart.policy
            );
            observe(
                state,
                unit,
                "failed",
                "exited",
                Some(false),
                None,
                Some(&message),
            );
            if notify {
                emit_unit_event(state, &unit.id, format!("[restart] {message}"));
                crate::util::audit(
                    "unit.restart_exhausted",
                    Some(&unit.id),
                    json!({
                        "unit_id": unit.id,
                        "driver": driver,
                        "attempts": attempts,
                        "max_attempts": max,
                        "reason": reason,
                        "policy": restart.policy,
                    }),
                    "reconcile",
                );
            }
            false
        }
    }
}

async fn reconcile_process(
    state: &SharedState,
    unit: &units::UnitView,
    restart: &cocktail_unit::RestartSpec,
    cfg: &ProcessSpec,
) {
    let workdir = workdir_for(&unit.id, cfg.workdir.as_deref());
    let desired_active = unit.desired == "active";

    let handle = state.unit_runtime.read().await.get(&unit.id).cloned();
    if let Some(handle) = handle {
        if handle.available().await {
            if desired_active {
                observe(
                    state,
                    unit,
                    "active",
                    "running",
                    Some(true),
                    Some(handle.child_id),
                    None,
                );
                note_active(&unit.id);
            } else {
                let _ = apply_desired_locked(
                    state,
                    &unit.id,
                    DesiredState::Inactive,
                    Some(unit.generation),
                )
                .await;
            }
            return;
        }
        state.unit_runtime.write().await.remove(&unit.id);
    }

    if desired_active {
        match adopt_existing(state, unit, cfg, &workdir).await {
            Ok(Some(handle)) => {
                observe(
                    state,
                    unit,
                    "active",
                    "running",
                    Some(true),
                    Some(handle.child_id),
                    None,
                );
                note_active(&unit.id);
            }
            Ok(None) => {
                let decision = restart_decision(&unit.id, &restart.policy, restart.max_attempts);
                if apply_restart_decision(
                    state,
                    unit,
                    restart,
                    "process",
                    "process is no longer running",
                    decision,
                ) && let Err(e) = activate_process(state, &unit.id, unit, cfg).await
                {
                    tracing::warn!(error = %e, unit = unit.id, "restart attempt failed");
                    emit_unit_event(state, &unit.id, format!("[restart] attempt failed: {e}"));
                }
            }
            Err(e) => {
                tracing::warn!(error = %e, unit = unit.id, "unit reattach failed");
                let decision = restart_decision(&unit.id, &restart.policy, restart.max_attempts);
                apply_restart_decision(
                    state,
                    unit,
                    restart,
                    "process",
                    &format!("reattach failed: {e}"),
                    decision,
                );
            }
        }
    } else {
        match adopt_existing(state, unit, cfg, &workdir).await {
            Ok(Some(_)) => {
                let _ = apply_desired_locked(
                    state,
                    &unit.id,
                    DesiredState::Inactive,
                    Some(unit.generation),
                )
                .await;
            }
            Ok(None) => {
                if unit
                    .state
                    .as_ref()
                    .is_some_and(|s| s.active_state != "inactive")
                {
                    observe(state, unit, "inactive", "dead", None, None, None);
                }
                clear_restart(&unit.id);
            }
            Err(e) => {
                let pid = unit.instances.first().and_then(|row| row.pid);
                observe(
                    state,
                    unit,
                    "unknown",
                    "observe",
                    Some(false),
                    pid,
                    Some(&e.to_string()),
                );
            }
        }
    }
}

async fn reconcile_container(
    state: &SharedState,
    unit: &units::UnitView,
    restart: &cocktail_unit::RestartSpec,
    cfg: &ContainerSpec,
) {
    let desired_active = unit.desired == "active";
    let status = match container_status(&unit.id, cfg).await {
        Ok(status) => status,
        Err(e) => {
            // B-04/B-08：观测失败不能继续假装 active/healthy。
            observe(
                state,
                unit,
                "unknown",
                "observe",
                Some(false),
                None,
                Some(&format!("container status unavailable: {e}")),
            );
            emit_unit_event(
                state,
                &unit.id,
                format!("[observe] container status unavailable: {e}"),
            );
            return;
        }
    };
    if status.running {
        if desired_active {
            observe(
                state,
                unit,
                "active",
                "running",
                Some(true),
                Some(status.pid),
                None,
            );
            note_active(&unit.id);
        } else {
            let _ = apply_desired_locked(
                state,
                &unit.id,
                DesiredState::Inactive,
                Some(unit.generation),
            )
            .await;
        }
    } else if desired_active {
        let reason = "container is no longer running";
        let decision = restart_decision(&unit.id, &restart.policy, restart.max_attempts);
        if apply_restart_decision(state, unit, restart, "container", reason, decision)
            && let Err(e) = activate_container(state, &unit.id, unit, cfg).await
        {
            tracing::warn!(error = %e, unit = unit.id, "container restart attempt failed");
            emit_unit_event(state, &unit.id, format!("[restart] attempt failed: {e}"));
        }
    } else if status.exists {
        let _ = apply_desired_locked(
            state,
            &unit.id,
            DesiredState::Inactive,
            Some(unit.generation),
        )
        .await;
    } else {
        if unit
            .state
            .as_ref()
            .is_some_and(|state| state.active_state != "inactive")
        {
            observe(state, unit, "inactive", "dead", None, None, None);
        }
        clear_restart(&unit.id);
    }
}

/// 观测刷新时的失败原因：如果 Unit 已经因为端口预检/readiness/launch 等明确失败
/// 并记录了根因，就不要用"进程不存在/观测不可用"这类通用信息覆盖 last_error。
fn preserved_failure_detail(unit: &units::UnitView, fallback: &str) -> String {
    if let Some(state) = unit.state.as_ref() {
        if state.active_state == "failed" {
            if let Some(existing) = state.last_error.as_deref().filter(|e| !e.is_empty()) {
                return existing.to_string();
            }
        }
    }
    fallback.to_string()
}

/// API 层用来刷新一次观测状态（GET detail 前调用）。
pub async fn refresh(state: &SharedState, id: &str) {
    let Ok(_lifecycle) = state.lifecycle_lock(id).try_lock_owned() else {
        return;
    };
    let Ok(conn) = state.db.try_conn() else {
        return;
    };
    let Ok(Some(unit)) = units::get(&conn, id) else {
        return;
    };
    drop(conn);
    if !units::is_generic(id) {
        return;
    }
    let Ok(spec) = units::generic_spec(&unit) else {
        return;
    };
    let Ok(cfg) = parse_config(&spec) else {
        return;
    };
    match cfg {
        DriverConfig::Process(cfg) => {
            let workdir = workdir_for(id, cfg.workdir.as_deref());
            let existing = { state.unit_runtime.read().await.get(id).cloned() };
            if let Some(handle) = existing {
                if handle.available().await {
                    observe(
                        state,
                        &unit,
                        "active",
                        "running",
                        Some(true),
                        Some(handle.child_id),
                        None,
                    );
                    return;
                }
                state.unit_runtime.write().await.remove(id);
            }
            match adopt_existing(state, &unit, &cfg, &workdir).await {
                Ok(Some(handle)) => observe(
                    state,
                    &unit,
                    "active",
                    "running",
                    Some(true),
                    Some(handle.child_id),
                    None,
                ),
                Ok(None) => {
                    // B-04：观测不到进程时按 desired 写明确状态，而不是保留 active/healthy。
                    if unit.desired == "active" {
                        // 保留既有失败根因（例如端口被占用、readiness 超时）。
                        let detail =
                            preserved_failure_detail(&unit, "process is no longer running");
                        observe(
                            state,
                            &unit,
                            "failed",
                            "exited",
                            Some(false),
                            None,
                            Some(&detail),
                        );
                    } else if unit
                        .state
                        .as_ref()
                        .is_some_and(|state| state.active_state != "inactive")
                    {
                        observe(state, &unit, "inactive", "dead", None, None, None);
                    }
                }
                Err(e) => {
                    let detail = preserved_failure_detail(
                        &unit,
                        &format!("process observation failed: {e}"),
                    );
                    observe(
                        state,
                        &unit,
                        "failed",
                        "observe",
                        Some(false),
                        None,
                        Some(&detail),
                    );
                }
            }
        }
        DriverConfig::Container(cfg) => match container_status(id, &cfg).await {
            Ok(status) => {
                if status.running {
                    observe(
                        state,
                        &unit,
                        "active",
                        "running",
                        Some(true),
                        Some(status.pid),
                        None,
                    );
                } else if unit.desired == "active" {
                    let detail = preserved_failure_detail(&unit, "container is no longer running");
                    observe(
                        state,
                        &unit,
                        "failed",
                        "exited",
                        Some(false),
                        None,
                        Some(&detail),
                    );
                } else if status.exists {
                    observe(
                        state,
                        &unit,
                        "failed",
                        "stop",
                        Some(false),
                        None,
                        Some("stopped container still exists"),
                    );
                } else if unit
                    .state
                    .as_ref()
                    .is_some_and(|state| state.active_state != "inactive")
                {
                    observe(state, &unit, "inactive", "dead", None, None, None);
                }
            }
            Err(e) => {
                let detail =
                    preserved_failure_detail(&unit, &format!("container status unavailable: {e}"));
                observe(
                    state,
                    &unit,
                    "unknown",
                    "observe",
                    Some(false),
                    None,
                    Some(&detail),
                );
            }
        },
    }
}

/// Job 超时/取消后的 best-effort 收尾：停止 runtime 侧执行体（不改 desired）。
pub async fn abort_after_timeout(state: &SharedState, id: &str, generation: u64) {
    let Ok(conn) = state.db.try_conn() else {
        return;
    };
    let Ok(Some(unit)) = units::get(&conn, id) else {
        return;
    };
    drop(conn);
    if !units::is_generic(id) || unit.generation != generation {
        return;
    }
    let Ok(spec) = units::generic_spec(&unit) else {
        return;
    };
    let Ok(cfg) = parse_config(&spec) else {
        return;
    };
    match cfg {
        DriverConfig::Process(cfg) => {
            let workdir = workdir_for(id, cfg.workdir.as_deref());
            let mut handle = state.unit_runtime.read().await.get(id).cloned();
            if handle.is_none() {
                handle = adopt_existing(state, &unit, &cfg, &workdir)
                    .await
                    .ok()
                    .flatten();
            }
            if let Some(handle) = handle {
                let pid = handle.child_id;
                let detail = match handle.stop(StopMode::Force).await {
                    Ok(()) => {
                        forget_handle(state, id, &handle).await;
                        "job interrupted; process stop issued".to_string()
                    }
                    Err(e) => format!("job interrupted; process stop failed: {e}"),
                };
                observe(
                    state,
                    &unit,
                    "failed",
                    "timeout",
                    Some(false),
                    Some(pid),
                    Some(&detail),
                );
            } else {
                observe(
                    state,
                    &unit,
                    "failed",
                    "timeout",
                    Some(false),
                    None,
                    Some("job timed out or was cancelled; process state is unknown"),
                );
            }
            emit_unit_event(state, id, "[job] timed out; best-effort stop issued");
        }
        DriverConfig::Container(cfg) => {
            let name = unit_container_name(id);
            let stopped = crate::init_call(
                "container.unit_stop",
                json!({"engine": cfg.engine, "name": name}),
            )
            .await;
            let detail = match &stopped {
                Ok(_) => "job timed out or was cancelled; container stop issued".to_string(),
                Err(e) => format!("job timed out or was cancelled; container stop failed: {e}"),
            };
            observe(
                state,
                &unit,
                "failed",
                "timeout",
                Some(false),
                None,
                Some(&detail),
            );
            emit_unit_event(state, id, format!("[job] {detail}"));
        }
    }
}

/// 读取 `data/logs/<safe_id>.console.log` 尾部 N 行（B-08）。
///
/// 文件不存在 / 读取失败返回空数组；容器 Unit 目前不采集 stdout，因此通常为空。
pub fn tail_console_log(unit_id: &str, tail: usize) -> Vec<String> {
    use std::io::BufRead;
    let path = cocktail_shared::paths::data_dir()
        .join("logs")
        .join(format!("{}.console.log", safe_instance_id(unit_id)));
    let Ok(file) = std::fs::File::open(path) else {
        return Vec::new();
    };
    let limit = tail.clamp(1, 2000);
    let mut ring: std::collections::VecDeque<String> =
        std::collections::VecDeque::with_capacity(limit);
    for line in std::io::BufReader::new(file).lines() {
        let Ok(line) = line else {
            break;
        };
        if ring.len() == limit {
            ring.pop_front();
        }
        ring.push_back(line);
    }
    ring.into_iter().collect()
}

pub fn schema(driver: &str) -> Value {
    let stop_props = json!({
        "stop_mode": {
            "type": "string",
            "enum": ["graceful", "force"],
            "default": "graceful",
            "description": "停止/删除/对齐时的停止方式；graceful 先优雅停止，超时后 force"
        },
        "grace_secs": {
            "type": "integer",
            "minimum": 1,
            "maximum": 3600,
            "default": DEFAULT_GRACE_SECS,
            "description": "graceful 停止的等待预算（秒）"
        }
    });
    match driver {
        "container" => json!({
            "type": "object",
            "required": ["image", "engine"],
            "properties": {
                "image": {"type": "string"},
                "engine": {"enum": ["docker", "podman"]},
                "command": {"type": ["string", "null"]},
                "args": {"type": "array", "items": {"type": "string"}},
                "workdir": {"type": "string"},
                "port": {"type": "integer", "minimum": 0, "maximum": 65535},
                "container_port": {"type": "integer", "minimum": 0, "maximum": 65535},
                "memory_mib": {"type": "integer", "minimum": 0},
                "cpu_limit": {"type": ["number", "null"]},
                "env": {"type": "object", "additionalProperties": {"type": "string"}},
                "stop_mode": stop_props["stop_mode"].clone(),
                "grace_secs": stop_props["grace_secs"].clone()
            }
        }),
        _ => json!({
            "type": "object",
            "required": ["command"],
            "properties": {
                "command": {"type": "string"},
                "args": {"type": "array", "items": {"type": "string"}},
                "workdir": {"type": "string"},
                "port": {"type": "integer", "minimum": 0, "maximum": 65535},
                "stop_mode": stop_props["stop_mode"].clone(),
                "grace_secs": stop_props["grace_secs"].clone()
            }
        }),
    }
}

pub fn action_defs(driver: &str) -> Value {
    match driver {
        "process" => json!([
            {
                "name": "command",
                "description": "Write a line to the process stdin",
                "schema": {
                    "type": "object",
                    "required": ["command"],
                    "properties": {"command": {"type": "string"}}
                }
            }
        ]),
        "container" => json!([
            {
                "name": "exec",
                "description": "Run a shell command inside the container",
                "schema": {
                    "type": "object",
                    "required": ["command"],
                    "properties": {"command": {"type": "string"}}
                }
            }
        ]),
        _ => json!([]),
    }
}

pub async fn invoke(
    state: &SharedState,
    id: &str,
    action: &str,
    params: Value,
) -> anyhow::Result<Value> {
    let (_unit, spec, cfg) = load_spec(state, id)?;
    let command = params
        .get("command")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|c| !c.is_empty())
        .ok_or_else(|| anyhow::anyhow!("command is required"))?;
    match (action, cfg) {
        ("command", DriverConfig::Process(_)) => {
            let handle = { state.unit_runtime.read().await.get(id).cloned() }
                .ok_or_else(|| anyhow::anyhow!("unit is not running"))?;
            handle.send_command(command.to_string()).await?;
            Ok(json!({"ok": true}))
        }
        ("exec", DriverConfig::Container(cfg)) => {
            let name = unit_container_name(id);
            crate::init_call(
                "container.unit_exec",
                json!({"engine": cfg.engine, "name": name, "command": command}),
            )
            .await?;
            Ok(json!({"ok": true}))
        }
        (other, _) => anyhow::bail!("unknown action {other} for driver {}", spec.driver),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn spec(kind: UnitKind, driver: &str, driver_spec: Value) -> UnitSpec {
        UnitSpec {
            kind,
            driver: driver.into(),
            desired: DesiredState::Inactive,
            deps: Default::default(),
            placement: Default::default(),
            resources: Default::default(),
            restart: Default::default(),
            labels: BTreeMap::new(),
            driver_spec,
        }
    }

    #[tokio::test]
    async fn generic_unit_rejects_partial_create_and_stale_edits() {
        let tmp = tempfile::tempdir().unwrap();
        let state = crate::state::test_state(&tmp.path().join("test.db")).await;
        let conn = state.db.try_conn().unwrap();
        let mut cfg = spec(UnitKind::Service, "process", json!({"command":"unused"}));
        cfg.desired = DesiredState::Active;
        conn.execute_batch("CREATE TRIGGER reject BEFORE INSERT ON unit_state BEGIN SELECT RAISE(ABORT,'reject'); END;").unwrap();
        assert!(units::create_generic(&conn, "partial", &cfg).is_err());
        assert!(units::generic_units(&conn).unwrap().is_empty());
        conn.execute_batch("DROP TRIGGER reject").unwrap();
        cfg.desired = DesiredState::Inactive;
        let old = units::create_generic(&conn, "before", &cfg).unwrap();
        assert!(old.state.is_some());
        let mut current = units::get(&conn, &old.id).unwrap().unwrap();
        units::set_desired(&conn, &mut current, DesiredState::Active).unwrap();
        assert!(units::update_generic(&conn, &old, Some("stale"), &cfg).is_err());
        let saved = units::get(&conn, &old.id).unwrap().unwrap();
        assert_eq!(saved.desired, "active");
        assert_eq!(saved.name, "before");
        assert_eq!(saved.generation, current.generation);
        let next = units::generic_spec(&saved).unwrap();
        assert_eq!(
            units::update_generic(&conn, &saved, Some("after"), &next)
                .unwrap()
                .name,
            "after"
        );
    }

    #[tokio::test]
    async fn reconcile_stops_live_inactive_unit_without_relocking() {
        let tmp = tempfile::tempdir().unwrap();
        let state = crate::state::test_state(&tmp.path().join("test.db")).await;
        let cfg = spec(UnitKind::Service, "process", json!({"command":"unused"}));
        let id = units::create_generic(&state.db.try_conn().unwrap(), "inactive", &cfg)
            .unwrap()
            .id;
        let handle = Arc::new(
            process::spawn_instance(
                safe_instance_id(&id),
                tmp.path().to_string_lossy().into_owned(),
                None,
                vec![],
                512,
                0,
                state.events.clone(),
            )
            .await
            .unwrap(),
        );
        assert!(handle.available().await);
        state
            .unit_runtime
            .write()
            .await
            .insert(id.clone(), handle.clone());
        for _ in 0..2 {
            tokio::time::timeout(Duration::from_secs(3), reconcile(&state))
                .await
                .unwrap();
            assert!(state.lifecycle_lock(&id).try_lock_owned().is_ok());
            assert!(!state.unit_runtime.read().await.contains_key(&id));
            assert!(!handle.available().await);
        }
    }

    #[test]
    fn validates_process_spec() {
        assert!(
            validate_spec(&spec(
                UnitKind::Service,
                "process",
                json!({"command": "/bin/sleep", "args": ["5"]})
            ))
            .is_ok()
        );
        assert!(validate_spec(&spec(UnitKind::Service, "process", json!({}))).is_err());
        assert!(
            validate_spec(&spec(UnitKind::Service, "docker", json!({"command": "x"}))).is_err()
        );
    }

    #[test]
    fn validates_container_spec() {
        let base = json!({"image": "nginx:alpine", "engine": "podman", "port": 8080});
        assert!(validate_spec(&spec(UnitKind::Container, "container", base)).is_ok());
        assert!(
            validate_spec(&spec(
                UnitKind::Container,
                "container",
                json!({"image": "nginx", "engine": "lxc"})
            ))
            .is_err()
        );
        assert!(
            validate_spec(&spec(
                UnitKind::Service,
                "container",
                json!({"image": "nginx", "engine": "docker"})
            ))
            .is_err()
        );
    }

    #[tokio::test]
    async fn container_preflight_rejects_a_live_listener() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        assert!(ensure_container_port_free(port).await.is_err());
        assert!(ensure_container_port_free(0).await.is_ok());
    }

    #[test]
    fn default_workdir_is_sanitized() {
        let dir = workdir_for("unit:abc/def", None);
        assert_eq!(dir, "data/units/unit_abc_def");
    }

    #[test]
    fn runtime_instance_id_is_path_safe() {
        // B-01：Windows 上 `:` 会生成非法日志路径，必须编码成安全字符。
        assert_eq!(
            safe_instance_id("unit:1b4e28ba-2fa1-11d2-883f-0016d3cca427"),
            "unit-1b4e28ba-2fa1-11d2-883f-0016d3cca427"
        );
        assert_eq!(safe_instance_id("unit:abc/def"), "unit-abc-def");
        assert_eq!(safe_instance_id(""), "unit-unit");
        assert!(!safe_instance_id("unit:abc:def").contains(':'));
        assert!(
            safe_instance_id("unit:abc/def")
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        );
    }

    #[test]
    fn validates_stop_mode_and_grace_secs() {
        assert!(
            validate_spec(&spec(
                UnitKind::Service,
                "process",
                json!({"command": "/bin/sleep", "stop_mode": "graceful", "grace_secs": 10})
            ))
            .is_ok()
        );
        assert!(
            validate_spec(&spec(
                UnitKind::Service,
                "process",
                json!({"command": "/bin/sleep", "stop_mode": "force"})
            ))
            .is_ok()
        );
        assert!(
            validate_spec(&spec(
                UnitKind::Service,
                "process",
                json!({"command": "/bin/sleep", "stop_mode": "nuke"})
            ))
            .is_err()
        );
        assert!(
            validate_spec(&spec(
                UnitKind::Service,
                "process",
                json!({"command": "/bin/sleep", "grace_secs": 0})
            ))
            .is_err()
        );
    }

    #[test]
    fn restart_backoff_grows_and_is_capped() {
        assert_eq!(restart_backoff(1).as_secs(), 2);
        assert_eq!(restart_backoff(2).as_secs(), 4);
        assert_eq!(restart_backoff(3).as_secs(), 8);
        assert_eq!(restart_backoff(10).as_secs(), 60);
    }

    #[test]
    fn restart_tracker_exhausts_after_max_attempts() {
        let id = "unit:restart-test";
        clear_restart(id);
        for attempt in 1..=3 {
            match restart_decision(id, "on-failure", 3) {
                RestartDecision::Go { attempt: got, max } => {
                    assert_eq!(got, attempt);
                    assert_eq!(max, 3);
                }
                _ => panic!("expected Go on attempt {attempt}"),
            }
            // 模拟退避已经过完。
            with_trackers(|trackers| {
                if let Some(tracker) = trackers.get_mut(id) {
                    tracker.next_at = None;
                }
            });
        }
        match restart_decision(id, "on-failure", 3) {
            RestartDecision::Stop {
                attempts, notify, ..
            } => {
                assert_eq!(attempts, 3);
                assert!(notify);
            }
            _ => panic!("expected Stop after max attempts"),
        }
        // 再次决策不应重复通知。
        match restart_decision(id, "on-failure", 3) {
            RestartDecision::Stop { notify, .. } => assert!(!notify),
            _ => panic!("expected Stop"),
        }
        clear_restart(id);
    }

    /// 回归：崩溃循环（每次"启动成功"后很快又崩）不得因"启动成功"清零 attempts。
    /// 只有连续稳定存活满 `RESTART_STABLE_WINDOW` 才重置预算。
    #[test]
    fn crash_loop_exhausts_attempts_and_stable_window_resets_them() {
        let loop_id = "unit:crash-loop";
        clear_restart(loop_id);
        for attempt in 1..=3 {
            with_trackers(|trackers| {
                if let Some(tracker) = trackers.get_mut(loop_id) {
                    tracker.next_at = None;
                }
            });
            match restart_decision(loop_id, "on-failure", 3) {
                RestartDecision::Go { attempt: got, .. } => assert_eq!(got, attempt),
                _ => panic!("expected Go on attempt {attempt}"),
            }
            // 刚启动成功就再次崩溃：note_active 不应清空计数。
            note_active(loop_id);
        }
        match restart_decision(loop_id, "on-failure", 3) {
            RestartDecision::Stop {
                attempts, notify, ..
            } => {
                assert_eq!(attempts, 3);
                assert!(notify);
            }
            _ => panic!("crash loop must stop after max attempts"),
        }
        clear_restart(loop_id);

        // 稳定窗口：未满 60s 不清零；满 60s 后清零并重新获得完整预算。
        let id = "unit:restart-stable";
        clear_restart(id);
        let base = Instant::now();
        assert!(matches!(
            restart_decision(id, "on-failure", 3),
            RestartDecision::Go { attempt: 1, .. }
        ));
        note_active_at(id, base);
        note_active_at(id, base + Duration::from_secs(59));
        with_trackers(|trackers| {
            if let Some(tracker) = trackers.get_mut(id) {
                tracker.next_at = None;
            }
        });
        match restart_decision(id, "on-failure", 3) {
            RestartDecision::Go { attempt: 2, .. } => {}
            _ => panic!("attempts must survive an unstable activation"),
        }
        // 第二轮启动后稳定存活满 60s → 计数清零。
        note_active_at(id, base + Duration::from_secs(100));
        note_active_at(id, base + Duration::from_secs(160));
        assert!(
            with_trackers(|trackers| !trackers.contains_key(id)),
            "stable active window must reset restart attempts"
        );
        clear_restart(id);
    }
}
