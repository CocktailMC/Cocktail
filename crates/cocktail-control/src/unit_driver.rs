//! P3a：通用 Unit 的 `process` Driver。
//!
//! Driver 负责把 `driver_spec` 解释成 runtime 的 `process.*` 调用，并把观测
//! 状态写回 `unit_state` / `unit_instances`。核心（Unit Manager/Job）不知道
//! command/args/port，只调用这里。
//!
//! 当前只支持 `kind=service, driver=process`；健康检查与自动重启留到后续阶段。

use std::sync::Arc;

use cocktail_shared::model::InstanceEvent;
use cocktail_shared::runtime::{LaunchKind, StopMode};
use cocktail_unit::{DesiredState, UnitKind, UnitSpec};
use serde::Deserialize;
use serde_json::Value;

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

pub fn validate_spec(spec: &UnitSpec) -> anyhow::Result<()> {
    spec.validate_core().map_err(anyhow::Error::msg)?;
    anyhow::ensure!(
        spec.kind == UnitKind::Service,
        "P3a only supports kind=service"
    );
    anyhow::ensure!(spec.driver == "process", "P3a only supports driver=process");
    if let Some(node) = spec.placement.node.as_deref() {
        anyhow::ensure!(
            cocktail_shared::model::is_local_node(node),
            "P3a only supports local placement"
        );
    }
    let cfg: ProcessSpec = serde_json::from_value(spec.driver_spec.clone())
        .map_err(|e| anyhow::anyhow!("invalid process driver_spec: {e}"))?;
    anyhow::ensure!(!cfg.command.trim().is_empty(), "command is required");
    Ok(())
}

fn load_spec(
    state: &SharedState,
    id: &str,
) -> anyhow::Result<(units::UnitView, UnitSpec, ProcessSpec)> {
    let conn = state.db.try_conn().map_err(anyhow::Error::from)?;
    let unit = units::get(&conn, id)?.ok_or_else(|| anyhow::anyhow!("unit not found"))?;
    anyhow::ensure!(units::is_generic(id), "unit {id} is not a generic unit");
    let spec = units::generic_spec(&unit)?;
    validate_spec(&spec)?;
    let cfg: ProcessSpec = serde_json::from_value(spec.driver_spec.clone())
        .map_err(|e| anyhow::anyhow!("invalid process driver_spec: {e}"))?;
    Ok((unit, spec, cfg))
}

fn workdir_for(id: &str, cfg: &ProcessSpec) -> String {
    if let Some(raw) = cfg
        .workdir
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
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

    // manager 也重启过：用上次记录的 pid + workdir 重新认领。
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
    let workdir = workdir_for(id, &cfg);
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

    if let Some(handle) = adopt_existing(state, &unit, &cfg, &workdir).await? {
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
            command: Some(cfg.command),
            args: cfg.args,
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

pub async fn deactivate(state: &SharedState, id: &str) -> anyhow::Result<()> {
    let (unit, _spec, cfg) = load_spec(state, id)?;
    set_desired(state, id, DesiredState::Inactive);
    let workdir = workdir_for(id, &cfg);
    let node = unit.node_id.as_deref();

    let mut handle = state.unit_runtime.write().await.remove(id);
    if handle.is_none() {
        handle = adopt_existing(state, &unit, &cfg, &workdir).await?;
    }
    if let Some(handle) = handle {
        let pid = handle.child_id;
        match handle.stop(StopMode::Force).await {
            Ok(()) => {}
            Err(e) => {
                // 句柄失败不代表进程一定还活着；把错误留下，交给 reconcile 判断。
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
    }
    observe(state, id, "inactive", "dead", None, None, node, None);
    Ok(())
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
        if unit.driver != "process" || unit.kind != "service" {
            continue;
        }
        if let Some(node) = unit.node_id.as_deref()
            && !cocktail_shared::model::is_local_node(node)
        {
            continue;
        }
        let Ok(spec) = units::generic_spec(&unit) else {
            continue;
        };
        let Ok(cfg) = serde_json::from_value::<ProcessSpec>(spec.driver_spec.clone()) else {
            continue;
        };
        let workdir = workdir_for(&unit.id, &cfg);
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
                    // 期望已停止：交给 deactivate 统一停。
                    let _ = deactivate(state, &unit.id).await;
                }
                continue;
            }
            state.unit_runtime.write().await.remove(&unit.id);
        }

        if desired_active {
            match adopt_existing(state, &unit, &cfg, &workdir).await {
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
        } else if let Ok(Some(_)) = adopt_existing(state, &unit, &cfg, &workdir).await {
            let _ = deactivate(state, &unit.id).await;
        }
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
    if unit.driver != "process" || !units::is_generic(id) {
        return;
    }
    let Ok(spec) = units::generic_spec(&unit) else {
        return;
    };
    let Ok(cfg) = serde_json::from_value::<ProcessSpec>(spec.driver_spec.clone()) else {
        return;
    };
    let workdir = workdir_for(id, &cfg);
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

/// 给 API 用的 driver 元信息。
pub fn schema() -> Value {
    serde_json::json!({
        "type": "object",
        "required": ["command"],
        "properties": {
            "command": {"type": "string"},
            "args": {"type": "array", "items": {"type": "string"}},
            "workdir": {"type": "string"},
            "port": {"type": "integer", "minimum": 0, "maximum": 65535}
        }
    })
}

// ---------------------------------------------------------------------------
// Actions
// ---------------------------------------------------------------------------

pub fn action_defs(driver: &str) -> Value {
    if driver == "process" {
        serde_json::json!([
            {
                "name": "command",
                "description": "Write a line to the process stdin",
                "schema": {
                    "type": "object",
                    "required": ["command"],
                    "properties": {"command": {"type": "string"}}
                }
            }
        ])
    } else {
        serde_json::json!([])
    }
}

pub async fn invoke(
    state: &SharedState,
    id: &str,
    action: &str,
    params: Value,
) -> anyhow::Result<Value> {
    let (unit, _spec, _cfg) = load_spec(state, id)?;
    anyhow::ensure!(unit.driver == "process", "unit has no process actions");
    match action {
        "command" => {
            let command = params
                .get("command")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|c| !c.is_empty())
                .ok_or_else(|| anyhow::anyhow!("command is required"))?;
            let handle = { state.unit_runtime.read().await.get(id).cloned() }
                .ok_or_else(|| anyhow::anyhow!("unit is not running"))?;
            handle.send_command(command.to_string()).await?;
            Ok(serde_json::json!({"ok": true}))
        }
        other => anyhow::bail!("unknown action {other}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn spec(driver: &str, driver_spec: Value) -> UnitSpec {
        UnitSpec {
            kind: UnitKind::Service,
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
                "process",
                serde_json::json!({"command": "/bin/sleep", "args": ["5"]})
            ))
            .is_ok()
        );
        assert!(validate_spec(&spec("process", serde_json::json!({}))).is_err());
        assert!(validate_spec(&spec("docker", serde_json::json!({"command": "x"}))).is_err());
    }

    #[test]
    fn default_workdir_is_sanitized() {
        let cfg = ProcessSpec {
            command: "x".into(),
            args: vec![],
            workdir: None,
            port: 0,
        };
        let dir = workdir_for("unit:abc/def", &cfg);
        assert_eq!(dir, "data/units/unit_abc_def");
    }
}
