//! P3a：通用 Unit 的 process / container Driver。
//!
//! Driver 负责把 `driver_spec` 解释成 runtime 的 `process.*` / `container.*`
//! 调用，并把观测状态写回 `unit_state` / `unit_instances`。核心（Unit
//! Manager/Job/Scheduler）不知道镜像、命令、端口，只调用这里。
//!
//! - `kind=service, driver=process`：command/args/workdir/port
//! - `kind=container, driver=container`：engine=docker|podman + image
//!
//! 健康检查与自动重启留到后续阶段。

use std::sync::Arc;

use cocktail_shared::model::InstanceEvent;
use cocktail_shared::runtime::{LaunchKind, StopMode, unit_container_name};
use cocktail_unit::{DesiredState, UnitKind, UnitSpec};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::db::TryConn;
use crate::instance::process;
use crate::state::SharedState;
use crate::units;

#[derive(Clone, Debug, Deserialize)]
pub struct ProcessSpec {
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub workdir: Option<String>,
    #[serde(default)]
    pub port: u16,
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
    format!("data/units/{safe}")
}

fn discard_events() -> tokio::sync::broadcast::Sender<InstanceEvent> {
    tokio::sync::broadcast::channel(16).0
}

#[allow(clippy::too_many_arguments)]
fn observe(
    state: &SharedState,
    id: &str,
    active: &str,
    sub: &str,
    healthy: Option<bool>,
    pid: Option<u32>,
    node: Option<&str>,
    error: Option<&str>,
) {
    let result = (|| -> anyhow::Result<()> {
        let conn = state.db.try_conn().map_err(anyhow::Error::from)?;
        units::set_observed(&conn, id, active, sub, healthy, pid, None, node, error)
    })();
    if let Err(e) = result {
        tracing::warn!(error = %e, unit = id, "failed to persist unit observation");
    }
}

fn set_desired(state: &SharedState, id: &str, desired: DesiredState) {
    if let Ok(conn) = state.db.try_conn()
        && let Err(e) = units::set_desired(&conn, id, desired)
    {
        tracing::warn!(error = %e, unit = id, "failed to persist desired state");
    }
}

async fn adopt_existing(
    state: &SharedState,
    unit: &units::UnitView,
    cfg: &ProcessSpec,
    workdir: &str,
) -> anyhow::Result<Option<Arc<process::ProcessHandle>>> {
    if let Some(info) = process::lookup(&unit.id).await? {
        let handle = process::adopt_running(
            unit.id.clone(),
            info.child_id,
            info.start_time,
            workdir.to_string(),
            discard_events(),
            info.container_name,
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
        && process::process_matches(pid, None, workdir)
            .await
            .unwrap_or(false)
    {
        let handle = process::adopt_running(
            unit.id.clone(),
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

pub async fn activate(state: &SharedState, id: &str) -> anyhow::Result<()> {
    let (unit, _spec, cfg) = load_spec(state, id)?;
    set_desired(state, id, DesiredState::Active);
    match cfg {
        DriverConfig::Process(cfg) => activate_process(state, id, &unit, &cfg).await,
        DriverConfig::Container(cfg) => activate_container(state, id, &unit, &cfg).await,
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
    let node = unit.node_id.as_deref();

    let existing = { state.unit_runtime.read().await.get(id).cloned() };
    if let Some(handle) = existing {
        if handle.available().await {
            observe(
                state,
                id,
                "active",
                "running",
                Some(true),
                Some(handle.child_id),
                node,
                None,
            );
            return Ok(());
        }
        state.unit_runtime.write().await.remove(id);
    }

    if let Some(handle) = adopt_existing(state, unit, cfg, &workdir).await? {
        observe(
            state,
            id,
            "active",
            "running",
            Some(true),
            Some(handle.child_id),
            node,
            None,
        );
        return Ok(());
    }

    observe(state, id, "activating", "start", None, None, node, None);
    let launched = process::launch(
        id.to_string(),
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
            state
                .unit_runtime
                .write()
                .await
                .insert(id.to_string(), Arc::new(handle));
            observe(
                state,
                id,
                "active",
                "running",
                Some(true),
                Some(pid),
                node,
                None,
            );
            Ok(())
        }
        Err(e) => {
            observe(
                state,
                id,
                "failed",
                "start",
                Some(false),
                None,
                node,
                Some(&e.to_string()),
            );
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
    let node = unit.node_id.as_deref();
    let name = unit_container_name(id);
    let container_port = if cfg.container_port == 0 {
        cfg.port
    } else {
        cfg.container_port
    };
    let env: Vec<String> = cfg.env.iter().map(|(k, v)| format!("{k}={v}")).collect();

    observe(state, id, "activating", "start", None, None, node, None);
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
            observe(
                state,
                id,
                "active",
                "running",
                Some(true),
                Some(status.pid),
                node,
                None,
            );
            Ok(())
        }
        Ok(_) => {
            observe(
                state,
                id,
                "failed",
                "start",
                Some(false),
                None,
                node,
                Some("container did not stay running"),
            );
            anyhow::bail!("container {name} exited immediately")
        }
        Err(e) => {
            observe(
                state,
                id,
                "failed",
                "start",
                Some(false),
                None,
                node,
                Some(&e.to_string()),
            );
            Err(e)
        }
    }
}

pub async fn deactivate(state: &SharedState, id: &str) -> anyhow::Result<()> {
    let (unit, _spec, cfg) = load_spec(state, id)?;
    set_desired(state, id, DesiredState::Inactive);
    match cfg {
        DriverConfig::Process(cfg) => deactivate_process(state, id, &unit, &cfg).await,
        DriverConfig::Container(cfg) => deactivate_container(state, id, &unit, &cfg).await,
    }
}

async fn deactivate_process(
    state: &SharedState,
    id: &str,
    unit: &units::UnitView,
    cfg: &ProcessSpec,
) -> anyhow::Result<()> {
    let workdir = workdir_for(id, cfg.workdir.as_deref());
    let node = unit.node_id.as_deref();
    let mut handle = state.unit_runtime.write().await.remove(id);
    if handle.is_none() {
        handle = adopt_existing(state, unit, cfg, &workdir).await?;
    }
    if let Some(handle) = handle {
        let pid = handle.child_id;
        if let Err(e) = handle.stop(StopMode::Force).await {
            observe(
                state,
                id,
                "failed",
                "stop",
                Some(false),
                Some(pid),
                node,
                Some(&e.to_string()),
            );
            return Err(e);
        }
    }
    observe(state, id, "inactive", "dead", None, None, node, None);
    Ok(())
}

async fn deactivate_container(
    state: &SharedState,
    id: &str,
    unit: &units::UnitView,
    cfg: &ContainerSpec,
) -> anyhow::Result<()> {
    let node = unit.node_id.as_deref();
    let name = unit_container_name(id);
    let result = crate::init_call(
        "container.unit_stop",
        json!({"engine": cfg.engine, "name": name}),
    )
    .await;
    if let Err(e) = result {
        // 引擎不可用时仍然允许把期望状态置为 inactive/删除 Unit，避免卡死。
        tracing::warn!(error = %e, unit = id, "container stop failed");
    }
    observe(state, id, "inactive", "dead", None, None, node, None);
    Ok(())
}

async fn container_status(id: &str, cfg: &ContainerSpec) -> Option<ContainerStatus> {
    let name = unit_container_name(id);
    match crate::init_call(
        "container.unit_status",
        json!({"engine": cfg.engine, "name": name}),
    )
    .await
    {
        Ok(value) => serde_json::from_value(value).ok(),
        Err(e) => {
            tracing::debug!(error = %e, unit = id, "container status unavailable");
            None
        }
    }
}

/// reconcile：只做 reattach 与期望状态对齐，不自动拉起崩溃进程（P3a）。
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
        let Ok(spec) = units::generic_spec(&unit) else {
            continue;
        };
        if let Some(node) = unit.node_id.as_deref()
            && !cocktail_shared::model::is_local_node(node)
        {
            continue;
        }
        match parse_config(&spec) {
            Ok(DriverConfig::Process(cfg)) => reconcile_process(state, &unit, &cfg).await,
            Ok(DriverConfig::Container(cfg)) => reconcile_container(state, &unit, &cfg).await,
            Err(_) => {}
        }
    }
}

async fn reconcile_process(state: &SharedState, unit: &units::UnitView, cfg: &ProcessSpec) {
    let workdir = workdir_for(&unit.id, cfg.workdir.as_deref());
    let desired_active = unit.desired == "active";
    let node = unit.node_id.as_deref();

    let handle = state.unit_runtime.read().await.get(&unit.id).cloned();
    if let Some(handle) = handle {
        if handle.available().await {
            if desired_active {
                observe(
                    state,
                    &unit.id,
                    "active",
                    "running",
                    Some(true),
                    Some(handle.child_id),
                    node,
                    None,
                );
            } else {
                let _ = deactivate(state, &unit.id).await;
            }
            return;
        }
        state.unit_runtime.write().await.remove(&unit.id);
    }

    if desired_active {
        match adopt_existing(state, unit, cfg, &workdir).await {
            Ok(Some(handle)) => observe(
                state,
                &unit.id,
                "active",
                "running",
                Some(true),
                Some(handle.child_id),
                node,
                None,
            ),
            Ok(None) => {
                if matches!(
                    unit.state.as_ref().map(|s| s.active_state.as_str()),
                    Some("active" | "activating")
                ) {
                    observe(
                        state,
                        &unit.id,
                        "failed",
                        "exited",
                        Some(false),
                        None,
                        node,
                        Some("process is no longer running"),
                    );
                }
            }
            Err(e) => {
                tracing::warn!(error = %e, unit = unit.id, "unit reattach failed");
            }
        }
    } else if let Ok(Some(_)) = adopt_existing(state, unit, cfg, &workdir).await {
        let _ = deactivate(state, &unit.id).await;
    }
}

async fn reconcile_container(state: &SharedState, unit: &units::UnitView, cfg: &ContainerSpec) {
    let desired_active = unit.desired == "active";
    let node = unit.node_id.as_deref();
    let Some(status) = container_status(&unit.id, cfg).await else {
        return;
    };
    if status.running {
        if desired_active {
            observe(
                state,
                &unit.id,
                "active",
                "running",
                Some(true),
                Some(status.pid),
                node,
                None,
            );
        } else {
            let _ = deactivate(state, &unit.id).await;
        }
    } else if desired_active {
        if matches!(
            unit.state.as_ref().map(|s| s.active_state.as_str()),
            Some("active" | "activating")
        ) {
            observe(
                state,
                &unit.id,
                "failed",
                "exited",
                Some(false),
                None,
                node,
                Some("container is no longer running"),
            );
        }
    } else {
        observe(state, &unit.id, "inactive", "dead", None, None, node, None);
    }
}

/// API 层用来刷新一次观测状态（GET detail 前调用）。
pub async fn refresh(state: &SharedState, id: &str) {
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
    let node = unit.node_id.as_deref();
    match cfg {
        DriverConfig::Process(cfg) => {
            let workdir = workdir_for(id, cfg.workdir.as_deref());
            let existing = { state.unit_runtime.read().await.get(id).cloned() };
            if let Some(handle) = existing {
                if handle.available().await {
                    observe(
                        state,
                        id,
                        "active",
                        "running",
                        Some(true),
                        Some(handle.child_id),
                        node,
                        None,
                    );
                    return;
                }
                state.unit_runtime.write().await.remove(id);
            }
            if let Ok(Some(handle)) = adopt_existing(state, &unit, &cfg, &workdir).await {
                observe(
                    state,
                    id,
                    "active",
                    "running",
                    Some(true),
                    Some(handle.child_id),
                    node,
                    None,
                );
            }
        }
        DriverConfig::Container(cfg) => {
            if let Some(status) = container_status(id, &cfg).await {
                if status.running {
                    observe(
                        state,
                        id,
                        "active",
                        "running",
                        Some(true),
                        Some(status.pid),
                        node,
                        None,
                    );
                } else if unit.desired == "active" {
                    observe(
                        state,
                        id,
                        "failed",
                        "exited",
                        Some(false),
                        None,
                        node,
                        Some("container is no longer running"),
                    );
                }
            }
        }
    }
}

pub fn schema(driver: &str) -> Value {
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
                "env": {"type": "object", "additionalProperties": {"type": "string"}}
            }
        }),
        _ => json!({
            "type": "object",
            "required": ["command"],
            "properties": {
                "command": {"type": "string"},
                "args": {"type": "array", "items": {"type": "string"}},
                "workdir": {"type": "string"},
                "port": {"type": "integer", "minimum": 0, "maximum": 65535}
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

    #[test]
    fn default_workdir_is_sanitized() {
        let dir = workdir_for("unit:abc/def", None);
        assert_eq!(dir, "data/units/unit_abc_def");
    }
}
