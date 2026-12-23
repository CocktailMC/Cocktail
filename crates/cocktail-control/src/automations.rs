use crate::db::AutomationRow;
use crate::db::TryConn;
use crate::instance::{CommandRequest, InstanceStatus};
use crate::state::SharedState;
use chrono::{Timelike, Utc};
use serde::Serialize;
use std::time::{Duration, Instant};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize)]
pub struct PanelEvent {
    pub id: String,
    pub at: String,
    pub level: String,
    pub instance_id: Option<String>,
    pub title: String,
    pub detail: String,
}

pub async fn emit(
    state: &SharedState,
    level: &str,
    instance_id: Option<&str>,
    title: &str,
    detail: &str,
) {
    let ev = PanelEvent {
        id: Uuid::new_v4().to_string(),
        at: Utc::now().to_rfc3339(),
        level: level.into(),
        instance_id: instance_id.map(|s| s.to_string()),
        title: title.into(),
        detail: detail.into(),
    };
    let mut g = state.feed.write().await;
    g.push_back(ev);
    while g.len() > 80 {
        g.pop_front();
    }
}

pub async fn list_events(state: &SharedState) -> Vec<PanelEvent> {
    state.feed.read().await.iter().cloned().rev().collect()
}

#[derive(Debug, serde::Deserialize)]
pub struct CreateAutomation {
    pub instance_id: Option<String>,
    pub name: String,
    pub condition: String,
    #[serde(default)]
    pub threshold: f32,
    #[serde(default)]
    pub duration_secs: u64,
    pub actions: Vec<String>,
    #[serde(default = "def_true")]
    pub enabled: bool,
}

fn def_true() -> bool {
    true
}

pub async fn create(state: &SharedState, req: CreateAutomation) -> anyhow::Result<AutomationRow> {
    let cond = req.condition.trim().to_ascii_lowercase();
    if !matches!(
        cond.as_str(),
        "tps_below" | "players_above" | "crashed" | "cpu_above"
    ) {
        anyhow::bail!("未知条件（tps_below / players_above / crashed / cpu_above）");
    }
    if req.actions.is_empty() {
        anyhow::bail!("至少一条动作");
    }
    let row = AutomationRow {
        id: Uuid::new_v4().to_string(),
        instance_id: req.instance_id.filter(|s| !s.is_empty()),
        name: req.name.trim().to_string(),
        enabled: req.enabled,
        condition: cond,
        threshold: req.threshold,
        duration_secs: req.duration_secs.min(3600),
        actions: req.actions,
        last_fired: None,
        created_at: Utc::now().to_rfc3339(),
    };
    if row.name.is_empty() {
        anyhow::bail!("名称不能为空");
    }
    let conn = state
        .db
        .try_conn()
        .map_err(|e| anyhow::anyhow!("database pool unavailable: {}", e.detail))?;
    crate::db::insert_automation(&conn, &row)?;
    Ok(row)
}

pub async fn tick(state: &SharedState) {
    let rules = {
        match state.db.try_conn() {
            Ok(conn) => crate::db::list_automations(&conn, None).unwrap_or_default(),
            Err(e) => {
                tracing::warn!(error = %e, "automations tick skipped: database pool unavailable");
                return;
            }
        }
    };
    for rule in rules {
        if !rule.enabled {
            continue;
        }
        let matched = match rule.condition.as_str() {
            "tps_below" | "players_above" | "cpu_above" => eval_metric(state, &rule).await,
            "crashed" => false,
            _ => false,
        };
        let key = rule.id.clone();
        if matched {
            let ready = if rule.duration_secs == 0 {
                true
            } else {
                let dur = Duration::from_secs(rule.duration_secs);
                let mut hold = state.ops.auto_hold.lock().await;
                let e = hold.entry(key.clone()).or_insert_with(Instant::now);
                e.elapsed() >= dur
            };
            if ready {
                fire(state, &rule).await;
                state.ops.auto_hold.lock().await.remove(&key);
            }
        } else {
            state.ops.auto_hold.lock().await.remove(&key);
        }
    }
}

async fn eval_metric(state: &SharedState, rule: &AutomationRow) -> bool {
    let g = state.instances.read().await;
    g.values()
        .filter(|i| {
            rule.instance_id
                .as_ref()
                .map(|id| &i.id == id)
                .unwrap_or(true)
        })
        .filter(|i| i.status == InstanceStatus::Running)
        .any(|i| {
            let m = i.last_metrics.as_ref();
            match rule.condition.as_str() {
                "tps_below" => m.and_then(|x| x.tps).is_some_and(|t| t < rule.threshold),
                "players_above" => m.is_some_and(|x| x.players as f32 > rule.threshold),
                "cpu_above" => m.is_some_and(|x| x.cpu_pct > rule.threshold),
                _ => false,
            }
        })
}

pub async fn on_crash(state: &SharedState, instance_id: &str, name: &str) {
    emit(
        state,
        "warn",
        Some(instance_id),
        &format!("{name} 崩溃"),
        "进程异常退出",
    )
    .await;
    let rules = {
        match state.db.try_conn() {
            Ok(conn) => crate::db::list_automations(&conn, Some(instance_id)).unwrap_or_default(),
            Err(e) => {
                tracing::warn!(error = %e, "crash automations skipped: database pool unavailable");
                Vec::new()
            }
        }
    };
    for rule in rules {
        if rule.enabled && rule.condition == "crashed" {
            fire(state, &rule).await;
        }
    }
}

async fn fire(state: &SharedState, rule: &AutomationRow) {
    if let Some(prev) = &rule.last_fired {
        if let Ok(t) = chrono::DateTime::parse_from_rfc3339(prev) {
            if Utc::now()
                .signed_duration_since(t.with_timezone(&Utc))
                .num_seconds()
                < 180
            {
                return;
            }
        }
    }
    let now = Utc::now().to_rfc3339();
    {
        match state.db.try_conn() {
            Ok(conn) => {
                let _ = crate::db::mark_automation_fired(&conn, &rule.id, &now);
            }
            Err(e) => {
                tracing::warn!(error = %e, "automation fire mark skipped: database pool unavailable");
            }
        }
    }
    emit(
        state,
        "ok",
        rule.instance_id.as_deref(),
        &format!("自动化「{}」触发", rule.name),
        &rule.actions.join(", "),
    )
    .await;
    for act in &rule.actions {
        let a = act.trim();
        if a == "notify_qq" || a == "qq" {
            crate::ops::notify_event(
                state,
                "自动化",
                &format!("{}: {}", rule.name, rule.condition),
            )
            .await;
        } else if a == "restart" {
            if let Some(id) = &rule.instance_id {
                let _ = crate::instance::restart_instance(state, id).await;
            }
        } else if a == "start" {
            if let Some(id) = &rule.instance_id {
                let _ = crate::instance::start_instance(state, id).await;
            }
        } else if let Some(id) = a.strip_prefix("start:") {
            let _ = crate::instance::start_instance(state, id.trim()).await;
        } else if let Some(cmd) = a.strip_prefix("command:") {
            if let Some(id) = &rule.instance_id {
                let _ = crate::instance::send_command(
                    state,
                    id,
                    CommandRequest {
                        command: cmd.trim().into(),
                    },
                )
                .await;
            }
        }
    }
    crate::util::audit(
        "automation.fire",
        rule.instance_id.as_deref(),
        serde_json::json!({ "name": rule.name, "actions": rule.actions }),
        "system",
    );
}

pub async fn run_backup_hours(state: &SharedState) {
    run_backups_at(state, chrono::Local::now()).await;
}

async fn run_backups_at(state: &SharedState, now: chrono::DateTime<chrono::Local>) {
    let ids: Vec<_> = state
        .instances
        .read()
        .await
        .values()
        .filter(|i| i.spec.backup_hour == Some(now.hour() as u8))
        .map(|i| i.id.clone())
        .collect();
    for id in ids {
        let stamp = format!("backup-hour:{id}:{}", now.date_naive());
        let retry = format!("backup-retry:{id}");
        let Ok(_guard) = state.lifecycle_lock(&retry).try_lock_owned() else {
            continue;
        };
        {
            let hold = state.ops.auto_hold.lock().await;
            if hold.contains_key(&stamp)
                || hold
                    .get(&retry)
                    .is_some_and(|at| at.elapsed() < Duration::from_secs(60))
            {
                continue;
            }
        }
        // create_backup already prunes after publication. Never prune on failure.
        let result = crate::instance::create_backup(state, &id).await;
        let mut hold = state.ops.auto_hold.lock().await;
        match result {
            Ok(_) => {
                hold.remove(&retry);
                hold.insert(stamp, Instant::now());
            }
            Err(error) => {
                hold.insert(retry, Instant::now());
                tracing::warn!(%id, %error, "daily backup failed");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::instance::{self, files};

    #[tokio::test]
    async fn daily_backup_preserves_history_until_retry_succeeds() {
        let tmp = tempfile::tempdir().unwrap();
        let state = crate::state::test_state(&tmp.path().join("test.db")).await;
        let now = chrono::Local::now();
        let view = instance::create_instance(&state, serde_json::from_value(serde_json::json!({
            "name":"Daily", "port":26723, "core":"demo", "backup_hour":now.hour(), "backup_keep":1
        })).unwrap()).await.unwrap();
        let id = &view.id;
        let dir = std::path::Path::new(&view.spec.workdir);
        let mut old = Vec::new();
        for n in 0..2 {
            std::fs::write(dir.join("level.dat"), [n]).unwrap();
            let backup = files::create_backup(id, &view.spec.workdir).await.unwrap();
            let path = files::backup_path(id, &backup.id).await.unwrap();
            old.push((path.clone(), std::fs::read(path).unwrap()));
        }
        state
            .instances
            .write()
            .await
            .get_mut(id)
            .unwrap()
            .spec
            .workdir
            .push_str("-absent");
        run_backups_at(&state, now).await;
        for (path, bytes) in old {
            assert_eq!(std::fs::read(path).unwrap(), bytes);
        }
        state
            .instances
            .write()
            .await
            .get_mut(id)
            .unwrap()
            .spec
            .workdir = view.spec.workdir.clone();
        std::fs::write(dir.join("level.dat"), [2]).unwrap();
        run_backups_at(&state, now).await;
        assert_eq!(files::list_backups(id).await.unwrap().len(), 2);
        *state
            .ops
            .auto_hold
            .lock()
            .await
            .get_mut(&format!("backup-retry:{id}"))
            .unwrap() -= Duration::from_secs(61);
        run_backups_at(&state, now).await;
        let backups = files::list_backups(id).await.unwrap();
        assert_eq!(backups.len(), 1);
        run_backups_at(&state, now).await;
        assert_eq!(files::list_backups(id).await.unwrap()[0].id, backups[0].id);
        std::fs::write(dir.join("level.dat"), [3]).unwrap();
        files::restore_backup(id, &backups[0].id, &view.spec.workdir)
            .await
            .unwrap();
        assert_eq!(std::fs::read(dir.join("level.dat")).unwrap(), [2]);
    }
}
