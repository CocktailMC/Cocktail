//! Cocktail System P2：Unit Manager。
//!
//! `instances` 仍是运行时的内存投影；`units` 表承载期望状态，并由
//! [`sync_snapshot`] 从实例快照推导：
//!
//! ```text
//! group:<instance>
//!   ├── service:<instance>
//!   ├── network:<instance>
//!   └── timer:<instance>
//! ```
//!
//! 这是"从 instances 迁移到 units"的第一步：reconcile 读取 `service:*`
//! 的 desired 状态，执行仍复用现有实例运行时。插件可以写入
//! `kind = "plugin.<id>"` 的 Unit；本模块只删改自己拥有的四个前缀，
//! 不会碰插件 Unit。

use std::collections::BTreeSet;

use crate::db_backend::{Connection, OptionalExtension, Row, params};
use chrono::Utc;
use serde::Serialize;
use serde_json::{Value, json};

use crate::db::TryConn;
use crate::instance::{Instance, InstanceStatus, Schedule};
use crate::state::SharedState;

pub const KIND_GROUP: &str = "group";
pub const KIND_SERVICE: &str = "service";
pub const KIND_NETWORK: &str = "network";
pub const KIND_TIMER: &str = "timer";

// ---------------------------------------------------------------------------
// 视图
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Serialize)]
pub struct UnitStateView {
    pub active_state: String,
    pub sub_state: String,
    pub healthy: Option<bool>,
    pub observed_at: Option<String>,
    pub last_error: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct UnitInstanceView {
    pub replica: u32,
    pub node_id: Option<String>,
    pub active_state: String,
    pub sub_state: String,
    pub healthy: Option<bool>,
    pub invocation_id: Option<String>,
    pub pid: Option<u32>,
    pub observed_at: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct UnitView {
    pub id: String,
    pub kind: String,
    pub driver: String,
    pub name: String,
    pub desired: String,
    pub generation: u64,
    pub node_id: Option<String>,
    pub labels: std::collections::BTreeMap<String, String>,
    pub spec: Value,
    pub created_at: String,
    pub updated_at: String,
    pub state: Option<UnitStateView>,
    pub instances: Vec<UnitInstanceView>,
}

#[derive(Clone, Debug, Serialize)]
pub struct LocalService {
    pub unit_id: String,
    pub instance_id: String,
    pub desired_active: bool,
    pub node_id: String,
}

// ---------------------------------------------------------------------------
// 适配
// ---------------------------------------------------------------------------

struct StateFields {
    active: &'static str,
    sub: &'static str,
    healthy: Option<bool>,
}

struct InstanceFields {
    node_id: String,
    active: &'static str,
    sub: &'static str,
    healthy: Option<bool>,
    invocation: String,
    pid: Option<u32>,
}

struct Adapted {
    id: String,
    kind: &'static str,
    name: String,
    spec: Value,
    desired: &'static str,
    node_id: String,
    state: StateFields,
    instance: Option<InstanceFields>,
}

fn status_fields(status: InstanceStatus) -> StateFields {
    use InstanceStatus::*;
    match status {
        Created => StateFields {
            active: "inactive",
            sub: "created",
            healthy: None,
        },
        Starting => StateFields {
            active: "activating",
            sub: "start",
            healthy: None,
        },
        Running => StateFields {
            active: "active",
            sub: "running",
            healthy: Some(true),
        },
        Stopping => StateFields {
            active: "deactivating",
            sub: "stop",
            healthy: None,
        },
        Stopped => StateFields {
            active: "inactive",
            sub: "dead",
            healthy: None,
        },
        Crashed => StateFields {
            active: "failed",
            sub: "exited",
            healthy: Some(false),
        },
    }
}

fn desired_state(active: bool) -> &'static str {
    if active { "active" } else { "inactive" }
}

fn runtime_label(runtime: crate::instance::RuntimeKind) -> String {
    format!("{runtime:?}").to_ascii_lowercase()
}

fn schedule_kind(kind: &crate::instance::ScheduleKind) -> String {
    format!("{kind:?}").to_ascii_lowercase()
}

fn adapt(inst: &Instance, schedules: &[Schedule]) -> Vec<Adapted> {
    let base = status_fields(inst.status);
    let service_active = inst.spec.desired_running;
    let node_id = if inst.spec.node_id.is_empty() {
        "local".to_string()
    } else {
        inst.spec.node_id.clone()
    };
    let group_id = format!("{KIND_GROUP}:{}", inst.id);
    let service_id = format!("{KIND_SERVICE}:{}", inst.id);
    let network_id = format!("{KIND_NETWORK}:{}", inst.id);
    let timer_id = format!("{KIND_TIMER}:{}", inst.id);

    let instance_schedules: Vec<Value> = schedules
        .iter()
        .filter(|schedule| schedule.instance_id == inst.id)
        .map(|schedule| {
            json!({
                "id": schedule.id,
                "kind": schedule_kind(&schedule.kind),
                "every_secs": schedule.every_secs,
                "enabled": schedule.enabled,
            })
        })
        .collect();
    let timer_active = inst.spec.backup_hour.is_some()
        || schedules
            .iter()
            .any(|schedule| schedule.instance_id == inst.id && schedule.enabled);
    let timer_state = if timer_active {
        StateFields {
            active: "active",
            sub: "waiting",
            healthy: None,
        }
    } else {
        StateFields {
            active: "inactive",
            sub: "dead",
            healthy: None,
        }
    };

    vec![
        Adapted {
            id: group_id.clone(),
            kind: KIND_GROUP,
            name: inst.spec.name.clone(),
            spec: json!({
                "instance_id": inst.id,
                "members": [service_id.clone(), network_id.clone(), timer_id.clone()],
            }),
            desired: desired_state(service_active),
            node_id: node_id.clone(),
            state: StateFields {
                active: base.active,
                sub: base.sub,
                healthy: base.healthy,
            },
            instance: None,
        },
        Adapted {
            id: service_id.clone(),
            kind: KIND_SERVICE,
            name: inst.spec.name.clone(),
            spec: json!({
                "instance_id": inst.id,
                "node_id": node_id,
                "runtime": runtime_label(inst.spec.runtime),
                "core": inst.spec.core,
                "port": inst.spec.port,
                "memory_mib": inst.spec.memory_mib,
                "workdir": inst.spec.workdir,
            }),
            desired: desired_state(service_active),
            node_id: node_id.clone(),
            state: StateFields {
                active: base.active,
                sub: base.sub,
                healthy: base.healthy,
            },
            instance: Some(InstanceFields {
                node_id,
                active: base.active,
                sub: base.sub,
                healthy: base.healthy,
                invocation: inst.generation.to_string(),
                pid: inst.last_pid,
            }),
        },
        Adapted {
            id: network_id,
            kind: KIND_NETWORK,
            name: format!("{}-net", inst.spec.name),
            spec: json!({
                "instance_id": inst.id,
                "scope": "global",
                "managed_by": "netops",
            }),
            desired: desired_state(service_active),
            node_id: inst.spec.node_id.clone(),
            state: StateFields {
                active: base.active,
                sub: "netops-global",
                healthy: base.healthy,
            },
            instance: None,
        },
        Adapted {
            id: timer_id,
            kind: KIND_TIMER,
            name: format!("{}-backup", inst.spec.name),
            spec: json!({
                "instance_id": inst.id,
                "action": "backup",
                "backup_hour": inst.spec.backup_hour,
                "schedules": instance_schedules,
            }),
            desired: desired_state(timer_active),
            node_id: inst.spec.node_id.clone(),
            state: timer_state,
            instance: None,
        },
    ]
}

// ---------------------------------------------------------------------------
// 同步
// ---------------------------------------------------------------------------

fn opt_bool(value: Option<bool>) -> Option<i64> {
    value.map(|v| if v { 1 } else { 0 })
}

/// 用实例快照重建适配出来的 Unit。幂等：同一快照重复调用结果一致。
pub fn sync_snapshot(
    conn: &Connection,
    instances: &[Instance],
    schedules: &[Schedule],
) -> anyhow::Result<()> {
    let tx = conn.unchecked_transaction()?;
    sync_snapshot_in(&tx, instances, schedules)?;
    tx.commit()?;
    Ok(())
}

pub(crate) fn sync_snapshot_in(
    tx: &crate::db_backend::Transaction<'_>,
    instances: &[Instance],
    schedules: &[Schedule],
) -> anyhow::Result<()> {
    let now = Utc::now().to_rfc3339();
    let mut keep = BTreeSet::new();

    for inst in instances {
        for unit in adapt(inst, schedules) {
            keep.insert(unit.id.clone());
            tx.execute(
                "INSERT INTO units
                    (id, kind, name, spec, desired, generation, node_id, driver, labels, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
                 ON CONFLICT(id) DO UPDATE SET
                    kind = excluded.kind,
                    name = excluded.name,
                    spec = excluded.spec,
                    desired = excluded.desired,
                    generation = excluded.generation,
                    node_id = excluded.node_id,
                    driver = excluded.driver,
                    labels = excluded.labels,
                    updated_at = excluded.updated_at",
                params![
                    &unit.id,
                    unit.kind,
                    &unit.name,
                    unit.spec.to_string(),
                    unit.desired,
                    inst.generation as i64,
                    &unit.node_id,
                    "minecraft",
                    "{}",
                    inst.created_at.to_rfc3339(),
                    inst.updated_at.to_rfc3339(),
                ],
            )?;
            tx.execute(
                "INSERT INTO unit_state (unit_id, active_state, sub_state, healthy, observed_at, last_error)
                 VALUES (?1, ?2, ?3, ?4, ?5, NULL)
                 ON CONFLICT(unit_id) DO UPDATE SET
                    active_state = excluded.active_state,
                    sub_state = excluded.sub_state,
                    healthy = excluded.healthy,
                    observed_at = excluded.observed_at,
                    last_error = excluded.last_error",
                params![
                    &unit.id,
                    unit.state.active,
                    unit.state.sub,
                    opt_bool(unit.state.healthy),
                    &now,
                ],
            )?;
            if let Some(row) = unit.instance {
                tx.execute(
                    "INSERT INTO unit_instances
                        (unit_id, replica, node_id, active_state, sub_state, healthy, invocation_id, pid, observed_at)
                     VALUES (?1, 0, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                     ON CONFLICT(unit_id, replica) DO UPDATE SET
                        node_id = excluded.node_id,
                        active_state = excluded.active_state,
                        sub_state = excluded.sub_state,
                        healthy = excluded.healthy,
                        invocation_id = excluded.invocation_id,
                        pid = excluded.pid,
                        observed_at = excluded.observed_at",
                    params![
                        &unit.id,
                        row.node_id,
                        row.active,
                        row.sub,
                        opt_bool(row.healthy),
                        row.invocation,
                        row.pid.map(i64::from),
                        &now,
                    ],
                )?;
            } else {
                tx.execute(
                    "DELETE FROM unit_instances WHERE unit_id = ?1",
                    params![&unit.id],
                )?;
            }
        }
    }

    let mut stmt = tx.prepare(
        "SELECT id FROM units
         WHERE id LIKE 'group:%' OR id LIKE 'service:%'
            OR id LIKE 'network:%' OR id LIKE 'timer:%'",
    )?;
    let existing: Vec<String> = stmt
        .query_map([], |row| row.get(0))?
        .filter_map(Result::ok)
        .collect();
    drop(stmt);
    for id in existing {
        if !keep.contains(&id) {
            tx.execute("DELETE FROM units WHERE id = ?1", params![id])?;
        }
    }

    Ok(())
}

// ---------------------------------------------------------------------------
// 查询
// ---------------------------------------------------------------------------

fn read_unit(row: &Row<'_>) -> rusqlite::Result<UnitView> {
    let raw_spec: String = row.get("spec")?;
    let spec: Value = serde_json::from_str(&raw_spec).unwrap_or(Value::Null);
    Ok(UnitView {
        id: row.get("id")?,
        kind: row.get("kind")?,
        driver: row.get("driver")?,
        name: row.get("name")?,
        desired: row.get("desired")?,
        generation: row.get::<_, i64>("generation")?.max(0) as u64,
        node_id: row.get("node_id")?,
        labels: serde_json::from_str(&row.get::<_, String>("labels")?).unwrap_or_default(),
        spec,
        created_at: row.get("created_at")?,
        updated_at: row.get("updated_at")?,
        state: None,
        instances: Vec::new(),
    })
}

fn load_state(conn: &Connection, unit_id: &str) -> anyhow::Result<Option<UnitStateView>> {
    Ok(conn
        .query_row(
            "SELECT active_state, sub_state, healthy, observed_at, last_error
             FROM unit_state WHERE unit_id = ?1",
            params![unit_id],
            |row| {
                Ok(UnitStateView {
                    active_state: row.get(0)?,
                    sub_state: row.get(1)?,
                    healthy: row.get::<_, Option<i64>>(2)?.map(|v| v != 0),
                    observed_at: row.get(3)?,
                    last_error: row.get(4)?,
                })
            },
        )
        .optional()?)
}

fn load_instances(conn: &Connection, unit_id: &str) -> anyhow::Result<Vec<UnitInstanceView>> {
    let mut stmt = conn.prepare(
        "SELECT replica, node_id, active_state, sub_state, healthy, invocation_id, pid, observed_at
         FROM unit_instances WHERE unit_id = ?1 ORDER BY replica ASC",
    )?;
    let rows = stmt.query_map(params![unit_id], |row| {
        Ok(UnitInstanceView {
            replica: row.get::<_, i64>(0)?.max(0) as u32,
            node_id: row.get(1)?,
            active_state: row.get(2)?,
            sub_state: row.get(3)?,
            healthy: row.get::<_, Option<i64>>(4)?.map(|v| v != 0),
            invocation_id: row.get(5)?,
            pid: row.get::<_, Option<i64>>(6)?.map(|v| v.max(0) as u32),
            observed_at: row.get(7)?,
        })
    })?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

pub fn list(conn: &Connection, kind: Option<&str>) -> anyhow::Result<Vec<UnitView>> {
    let sql = "SELECT id, kind, name, spec, desired, generation, node_id, driver, labels,
                      created_at, updated_at
               FROM units WHERE (kind = ?1 OR ?1 IS NULL) ORDER BY kind ASC, id ASC";
    let mut stmt = conn.prepare(sql)?;
    let rows = stmt.query_map(params![kind], read_unit)?;
    let mut units = Vec::new();
    for row in rows {
        units.push(row?);
    }
    drop(stmt);
    for unit in &mut units {
        unit.state = load_state(conn, &unit.id)?;
        unit.instances = load_instances(conn, &unit.id)?;
    }
    Ok(units)
}

pub fn get(conn: &Connection, id: &str) -> anyhow::Result<Option<UnitView>> {
    let mut unit = conn
        .query_row(
            "SELECT id, kind, name, spec, desired, generation, node_id, driver, labels,
                    created_at, updated_at
             FROM units WHERE id = ?1",
            params![id],
            read_unit,
        )
        .optional()?;
    if let Some(unit) = unit.as_mut() {
        unit.state = load_state(conn, id)?;
        unit.instances = load_instances(conn, id)?;
    }
    Ok(unit)
}

/// reconcile 的输入：本地所有 service Unit 的期望状态。
pub fn local_services(state: &SharedState) -> Vec<LocalService> {
    let Ok(conn) = state.db.try_conn() else {
        return Vec::new();
    };
    let Ok(mut stmt) = conn.prepare(
        "SELECT id, spec, desired, node_id FROM units
             WHERE kind = 'service' AND driver = 'minecraft'",
    ) else {
        return Vec::new();
    };
    let Ok(rows) = stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, Option<String>>(3)?,
        ))
    }) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for row in rows.flatten() {
        let (unit_id, raw_spec, desired, node_id) = row;
        let Ok(spec) = serde_json::from_str::<Value>(&raw_spec) else {
            continue;
        };
        let Some(instance_id) = spec.get("instance_id").and_then(Value::as_str) else {
            continue;
        };
        let node_id = node_id.unwrap_or_else(|| "local".into());
        if !cocktail_shared::model::is_local_node(&node_id) {
            continue;
        }
        out.push(LocalService {
            unit_id,
            instance_id: instance_id.to_string(),
            desired_active: desired == "active",
            node_id,
        });
    }
    out
}

/// 解析 Unit 对应的实例 ID，供 `/system/units/{id}/activate` 使用。
pub fn instance_id_for(state: &SharedState, unit_id: &str) -> anyhow::Result<String> {
    let conn = state.db.try_conn().map_err(anyhow::Error::from)?;
    let raw: String = conn
        .query_row(
            "SELECT spec FROM units WHERE id = ?1",
            params![unit_id],
            |row| row.get(0),
        )
        .optional()?
        .ok_or_else(|| anyhow::anyhow!("unit not found"))?;
    let spec: Value = serde_json::from_str(&raw)?;
    spec.get("instance_id")
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| anyhow::anyhow!("unit is not backed by an instance"))
}

// ---------------------------------------------------------------------------
// 测试
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// 通用 Unit（P3a）
// ---------------------------------------------------------------------------

/// P3a 生成的通用 Unit ID 前缀；适配器 Unit 使用 `group:/service:/...`。
pub const GENERIC_PREFIX: &str = "unit:";

pub fn is_generic(id: &str) -> bool {
    id.starts_with(GENERIC_PREFIX)
}

pub fn generic_spec(unit: &UnitView) -> anyhow::Result<cocktail_unit::UnitSpec> {
    serde_json::from_value(unit.spec.clone()).map_err(|e| anyhow::anyhow!("invalid unit spec: {e}"))
}

pub fn generic_units(conn: &Connection) -> anyhow::Result<Vec<UnitView>> {
    Ok(list(conn, None)?
        .into_iter()
        .filter(|unit| is_generic(&unit.id))
        .collect())
}

pub fn create_generic(
    conn: &Connection,
    name: &str,
    spec: &cocktail_unit::UnitSpec,
) -> anyhow::Result<UnitView> {
    spec.validate_core().map_err(anyhow::Error::msg)?;
    let id = format!("{GENERIC_PREFIX}{}", uuid::Uuid::new_v4());
    let now = Utc::now().to_rfc3339();
    let node = spec
        .placement
        .node
        .clone()
        .filter(|n| !n.trim().is_empty())
        .unwrap_or_else(|| "local".into());
    conn.execute(
        "INSERT INTO units
            (id, kind, name, spec, desired, generation, node_id, driver, labels, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, 0, ?6, ?7, ?8, ?9, ?9)",
        params![
            &id,
            spec.kind.as_str(),
            name,
            serde_json::to_string(spec)?,
            spec.desired.as_str(),
            &node,
            &spec.driver,
            serde_json::to_string(&spec.labels)?,
            &now,
        ],
    )?;
    conn.execute(
        "INSERT INTO unit_state (unit_id, active_state, sub_state, healthy, observed_at, last_error)
         VALUES (?1, 'inactive', 'dead', NULL, ?2, NULL)
         ON CONFLICT(unit_id) DO NOTHING",
        params![&id, &now],
    )?;
    get(conn, &id)?.ok_or_else(|| anyhow::anyhow!("unit disappeared after create"))
}

pub fn update_generic(
    conn: &Connection,
    id: &str,
    name: Option<&str>,
    spec: Option<&cocktail_unit::UnitSpec>,
    labels: Option<&std::collections::BTreeMap<String, String>>,
) -> anyhow::Result<UnitView> {
    let current = get(conn, id)?.ok_or_else(|| anyhow::anyhow!("unit not found"))?;
    anyhow::ensure!(is_generic(id), "unit {id} is managed by an adapter");
    let mut next = match spec {
        Some(spec) => spec.clone(),
        None => generic_spec(&current)?,
    };
    if let Some(labels) = labels {
        next.labels = labels.clone();
    }
    let name = name.unwrap_or(&current.name).to_string();
    let now = Utc::now().to_rfc3339();
    conn.execute(
        "UPDATE units SET name = ?1, spec = ?2, desired = ?3, driver = ?4,
            labels = ?5, node_id = ?6, generation = generation + 1, updated_at = ?7
         WHERE id = ?8",
        params![
            &name,
            serde_json::to_string(&next)?,
            next.desired.as_str(),
            &next.driver,
            serde_json::to_string(&next.labels)?,
            next.placement.node.as_deref().unwrap_or("local"),
            &now,
            id,
        ],
    )?;
    get(conn, id)?.ok_or_else(|| anyhow::anyhow!("unit disappeared after update"))
}

pub fn delete_generic(conn: &Connection, id: &str) -> anyhow::Result<()> {
    anyhow::ensure!(is_generic(id), "unit {id} is managed by an adapter");
    let changed = conn.execute("DELETE FROM units WHERE id = ?1", params![id])?;
    anyhow::ensure!(changed == 1, "unit not found");
    Ok(())
}

pub fn target_generation(unit: &UnitView, desired: cocktail_unit::DesiredState) -> u64 {
    unit.generation
        .saturating_add(u64::from(unit.desired != desired.as_str()))
}

pub fn set_desired(
    conn: &Connection,
    unit: &mut UnitView,
    desired: cocktail_unit::DesiredState,
) -> anyhow::Result<()> {
    let generation = target_generation(unit, desired);
    let mut spec = generic_spec(unit)?;
    spec.desired = desired;
    let now = Utc::now().to_rfc3339();
    let changed = conn.execute(
        "UPDATE units SET desired = ?1, generation = ?2, updated_at = ?3, spec = ?4
         WHERE id = ?5 AND generation = ?6",
        params![
            desired.as_str(),
            generation,
            now,
            serde_json::to_string(&spec)?,
            &unit.id,
            unit.generation
        ],
    )?;
    anyhow::ensure!(changed == 1, "unit {} changed before dispatch", unit.id);
    unit.generation = generation;
    unit.desired = desired.as_str().into();
    unit.updated_at = now;
    unit.spec = serde_json::to_value(spec)?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub fn set_observed(
    conn: &mut Connection,
    unit: &UnitView,
    active_state: &str,
    sub_state: &str,
    healthy: Option<bool>,
    pid: Option<u32>,
    invocation: Option<&str>,
    last_error: Option<&str>,
) -> anyhow::Result<()> {
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let current: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM units WHERE id = ?1 AND generation = ?2)",
        params![&unit.id, unit.generation],
        |row| row.get(0),
    )?;
    anyhow::ensure!(current, "unit {} changed before observation", unit.id);
    let id = &unit.id;
    let node = unit.node_id.as_deref();
    let now = Utc::now().to_rfc3339();
    tx.execute(
        "INSERT INTO unit_state (unit_id, active_state, sub_state, healthy, observed_at, last_error)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT(unit_id) DO UPDATE SET
            active_state = excluded.active_state,
            sub_state = excluded.sub_state,
            healthy = excluded.healthy,
            observed_at = excluded.observed_at,
            last_error = excluded.last_error",
        params![
            id,
            active_state,
            sub_state,
            healthy.map(|v| if v { 1 } else { 0 }),
            &now,
            last_error,
        ],
    )?;
    tx.execute(
        "INSERT INTO unit_instances
            (unit_id, replica, node_id, active_state, sub_state, healthy, invocation_id, pid, observed_at)
         VALUES (?1, 0, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
         ON CONFLICT(unit_id, replica) DO UPDATE SET
            node_id = excluded.node_id,
            active_state = excluded.active_state,
            sub_state = excluded.sub_state,
            healthy = excluded.healthy,
            invocation_id = excluded.invocation_id,
            pid = excluded.pid,
            observed_at = excluded.observed_at",
        params![
            id,
            node.unwrap_or("local"),
            active_state,
            sub_state,
            healthy.map(|v| if v { 1 } else { 0 }),
            invocation,
            pid.map(i64::from),
            &now,
        ],
    )?;
    tx.commit()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::handlers::testutil::request;
    use crate::state::test_state;
    use axum::http::StatusCode;

    async fn create(state: &SharedState, port: u16) -> String {
        let (status, body) = request(
            state,
            "POST",
            "/api/v1/instances",
            None,
            Some(json!({
                "name": "UnitTest",
                "port": port,
            })),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "create instance: {body}");
        body["id"].as_str().unwrap().to_string()
    }

    #[tokio::test]
    async fn instance_adapts_to_group() {
        let tmp = tempfile::tempdir().unwrap();
        let state = test_state(&tmp.path().join("t.db")).await;
        let id = create(&state, 26590).await;

        let conn = state.db.try_conn().unwrap();
        let units = list(&conn, None).unwrap();
        assert_eq!(units.len(), 4);
        let kinds: Vec<&str> = units.iter().map(|u| u.kind.as_str()).collect();
        assert_eq!(kinds, vec!["group", "network", "service", "timer"]);

        let service = get(&conn, &format!("service:{id}")).unwrap().unwrap();
        assert_eq!(service.desired, "inactive");
        assert_eq!(service.state.as_ref().unwrap().active_state, "inactive");
        assert_eq!(service.instances.len(), 1);
        assert_eq!(service.instances[0].node_id.as_deref(), Some("local"));

        let group = get(&conn, &format!("group:{id}")).unwrap().unwrap();
        let members = group.spec["members"].as_array().unwrap();
        assert_eq!(members.len(), 3);
        assert!(members.iter().any(|m| m == &format!("service:{id}")));
        drop(conn);
    }

    #[tokio::test]
    async fn state_follows_instance_status() {
        let tmp = tempfile::tempdir().unwrap();
        let state = test_state(&tmp.path().join("t.db")).await;
        let id = create(&state, 26591).await;

        {
            let mut guard = state.instances.write().await;
            let inst = guard.get_mut(&id).unwrap();
            inst.status = InstanceStatus::Running;
            inst.last_pid = Some(4242);
            inst.generation = 3;
        }
        state.persist().await.unwrap();

        let conn = state.db.try_conn().unwrap();
        let service = get(&conn, &format!("service:{id}")).unwrap().unwrap();
        let st = service.state.as_ref().unwrap();
        assert_eq!(st.active_state, "active");
        assert_eq!(st.sub_state, "running");
        assert_eq!(service.generation, 3);
        assert_eq!(service.instances[0].pid, Some(4242));
        assert_eq!(service.instances[0].invocation_id.as_deref(), Some("3"));
        drop(conn);
    }

    #[tokio::test]
    async fn delete_removes_adapted_units() {
        let tmp = tempfile::tempdir().unwrap();
        let state = test_state(&tmp.path().join("t.db")).await;
        let id = create(&state, 26592).await;

        let (status, _) = request(
            &state,
            "DELETE",
            &format!("/api/v1/instances/{id}"),
            None,
            None,
        )
        .await;
        assert_eq!(status, StatusCode::NO_CONTENT);

        let conn = state.db.try_conn().unwrap();
        assert!(list(&conn, None).unwrap().is_empty());
        let states: i64 = conn
            .query_row("SELECT COUNT(*) FROM unit_state", [], |row| row.get(0))
            .unwrap();
        let instances: i64 = conn
            .query_row("SELECT COUNT(*) FROM unit_instances", [], |row| row.get(0))
            .unwrap();
        assert_eq!(states, 0);
        assert_eq!(instances, 0);
        drop(conn);
    }

    #[tokio::test]
    async fn local_services_use_unit_desired_state() {
        let tmp = tempfile::tempdir().unwrap();
        let state = test_state(&tmp.path().join("t.db")).await;
        let id = create(&state, 26593).await;

        let services = local_services(&state);
        assert_eq!(services.len(), 1);
        assert!(!services[0].desired_active);
        assert_eq!(services[0].instance_id, id);

        {
            let mut guard = state.instances.write().await;
            guard.get_mut(&id).unwrap().spec.desired_running = true;
        }
        state.persist().await.unwrap();
        let services = local_services(&state);
        assert!(services[0].desired_active);
    }
}
