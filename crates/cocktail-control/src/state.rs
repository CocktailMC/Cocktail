use crate::automations::PanelEvent;
use crate::db;
use crate::db::TryConn;
use crate::instance::{self, Instance, InstanceEvent, LogLine, Schedule};
use crate::ops::OpsRuntime;
use axum::Router;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock, Weak};
use tokio::sync::{Mutex, RwLock, broadcast};

pub type SharedState = Arc<AppState>;

pub(crate) fn control_bind(value: Option<&str>) -> anyhow::Result<std::net::SocketAddr> {
    value
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("127.0.0.1:11011")
        .parse()
        .map_err(|_| anyhow::anyhow!("COCKTAIL_BIND 必须是有效的 IP:端口"))
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct NodeLive {
    pub cpu_pct: f32,
    pub memory_mib: f32,
    pub rx_bps: f32,
    pub tx_bps: f32,
    pub nics: Vec<crate::proto::NicStat>,
    pub tcp_estab: u32,
    pub tcp_syn_recv: u32,
    pub tcp_time_wait: u32,
    pub protocol_version: u32,
    pub last_ack_seq: u64,
}

pub(crate) const LOG_BUFFER: usize = 500;
pub(crate) const METRIC_BUFFER: usize = 120;
fn state_path() -> PathBuf {
    cocktail_shared::paths::data_dir().join("state.json")
}

pub struct AppState {
    pub instances: RwLock<HashMap<String, Instance>>,
    lifecycle_locks: std::sync::Mutex<HashMap<String, Weak<Mutex<()>>>>,
    pub(crate) placement_lock: Mutex<()>,
    pub(crate) persist_lock: Arc<Mutex<()>>,
    pub(crate) setup_lock: Arc<Mutex<()>>,
    state_path: PathBuf,
    pub(crate) scheduler_tick: Mutex<()>,
    pub schedules: RwLock<Vec<Schedule>>,
    pub events: broadcast::Sender<InstanceEvent>,
    pub log_buffers: RwLock<HashMap<String, VecDeque<LogLine>>>,
    pub metric_history: RwLock<HashMap<String, VecDeque<instance::MetricSample>>>,
    pub db: crate::db::DbPool,
    pub(crate) agents: Mutex<HashMap<String, crate::cluster::AgentConnection>>,
    pub http: reqwest::Client,
    pub ops: OpsRuntime,
    pub feed: RwLock<VecDeque<PanelEvent>>,
    pub node_live: RwLock<HashMap<String, NodeLive>>,
    /// P3a：通用 Unit 的活句柄（driver 管理）。
    pub unit_runtime: RwLock<HashMap<String, Arc<crate::instance::ProcessHandle>>>,
    pub plugin_host: String,
    /// 插件机器 Token（来自 `COCKTAIL_PLUGIN_TOKEN` 或 `data/.plugin-token`）。
    /// 它只对应受限的 `plugin` 角色（见 auth::permissions / lib.rs 路径白名单），
    /// 不再等价于超管。`COCKTAIL_API_TOKEN` 才是 owner 级机器 Token。
    pub plugin_token: String,

    pub plugins: std::sync::Mutex<crate::plugin_bridge::PluginRegistry>,

    pub plane: OnceLock<Router>,
    /// owner 级机器 Token（`COCKTAIL_API_TOKEN`），语义仍为超管。
    pub env_api_token: Option<String>,
    pub env_webhook_url: Option<String>,
    pub bind: String,
    pub login_limiter: std::sync::Arc<crate::hardening::RateLimiter>,
    pub login_workers: Arc<tokio::sync::Semaphore>,
}

#[derive(Serialize, Deserialize)]
struct PersistedState {
    instances: Vec<Instance>,
    #[serde(default)]
    schedules: Vec<Schedule>,
}

impl AppState {
    #[cfg(test)]
    pub fn new() -> Self {
        Self::try_new().expect("initialize control state")
    }

    pub fn try_new() -> anyhow::Result<Self> {
        let bind = control_bind(std::env::var("COCKTAIL_BIND").ok().as_deref())?.to_string();
        let (events, _) = broadcast::channel(2048);
        crate::http::attach_events(events.clone());
        let db = db::pool()?;
        let (instances, schedules, setup_pending) = {
            let conn = db.get()?;
            db::ensure_local_node(&conn)?;
            let (instances, schedules) = hydrate_state(&conn)?;
            let snapshot: Vec<Instance> =
                instances.values().map(Instance::persist_snapshot).collect();
            crate::units::sync_snapshot(&conn, &snapshot, &schedules)?;
            let setup_pending = crate::auth::setup_required(&conn)?;
            (instances, schedules, setup_pending)
        };
        let env_api_token = std::env::var("COCKTAIL_API_TOKEN")
            .ok()
            .filter(|s| !s.is_empty());
        let env_webhook_url = std::env::var("COCKTAIL_WEBHOOK_URL")
            .ok()
            .filter(|s| !s.is_empty());
        let plugin_host = crate::plugin_bridge::default_host_url();
        let plugin_token = crate::plugin_bridge::resolve_token();
        let plugins = std::sync::Mutex::new(crate::plugin_bridge::PluginRegistry::default());
        let http = crate::http::builder()
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        let state = Self {
            instances: RwLock::new(instances),
            lifecycle_locks: std::sync::Mutex::new(HashMap::new()),
            placement_lock: Mutex::new(()),
            persist_lock: Arc::default(),
            setup_lock: Arc::default(),
            state_path: state_path(),
            scheduler_tick: Mutex::default(),
            schedules: RwLock::new(schedules),
            events,
            log_buffers: RwLock::new(HashMap::new()),
            metric_history: RwLock::new(HashMap::new()),
            db,
            agents: Mutex::new(HashMap::new()),
            http,
            ops: OpsRuntime::new(),
            feed: RwLock::new(VecDeque::new()),
            node_live: RwLock::new(HashMap::new()),
            unit_runtime: RwLock::new(HashMap::new()),
            plugin_host,
            plugin_token,
            plugins,
            plane: OnceLock::new(),
            env_api_token,
            env_webhook_url,
            bind,
            login_workers: Arc::new(tokio::sync::Semaphore::new(4)),
            login_limiter: std::sync::Arc::new(crate::hardening::RateLimiter::new(
                crate::hardening::RateRule::new(5.0, 0.2),
            )),
        };
        if setup_pending {
            tracing::warn!("super-admin not initialized — first-run setup required");
        } else {
            tracing::info!(database = ?state.db.kind(), "super-admin auth enabled");
        }
        if state.env_api_token.is_some() {
            tracing::info!("machine API token also enabled (COCKTAIL_API_TOKEN)");
        }
        Ok(state)
    }

    /// A lifecycle operation holds only its own unit's lock. Weak entries allow
    /// locks for deleted instances and completed operations to be reclaimed.
    pub(crate) fn lifecycle_lock(&self, unit: &str) -> Arc<Mutex<()>> {
        let mut locks = self
            .lifecycle_locks
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        locks.retain(|_, lock| lock.strong_count() != 0);
        if let Some(lock) = locks.get(unit).and_then(Weak::upgrade) {
            return lock;
        }
        let lock = Arc::new(Mutex::new(()));
        locks.insert(unit.to_string(), Arc::downgrade(&lock));
        lock
    }

    pub(crate) fn instance_lifecycle_lock(&self, id: &str) -> Arc<Mutex<()>> {
        self.lifecycle_lock(&format!("service:{id}"))
    }

    pub async fn effective_webhook(&self) -> Option<String> {
        let conn = self.db.try_conn().ok()?;
        let row = db::panel(&conn).ok();
        drop(conn);
        if let Some(url) = row.and_then(|r| r.webhook_url).filter(|s| !s.is_empty()) {
            return Some(url);
        }
        self.env_webhook_url.clone()
    }

    pub async fn bearer_ok(&self, token: &str) -> bool {
        // 全部走恒定时间比较，避免时序侧信道泄漏 token 前缀。
        if let Some(expected) = self.env_api_token.as_ref() {
            if crate::crypto::ct_eq(expected.as_bytes(), token.as_bytes()) {
                return true;
            }
        }
        if !self.plugin_token.is_empty()
            && crate::crypto::ct_eq(self.plugin_token.as_bytes(), token.as_bytes())
        {
            return true;
        }
        let Ok(conn) = self.db.try_conn() else {
            return false;
        };
        db::session_lookup(&conn, token).ok().flatten().is_some()
    }

    pub async fn token_role(&self, token: &str) -> Option<(String, String)> {
        // 与 bearer_ok 保持一致：恒定时间比较，避免时序侧信道。
        let env_match = self
            .env_api_token
            .as_ref()
            .is_some_and(|expected| crate::crypto::ct_eq(expected.as_bytes(), token.as_bytes()));
        let plugin_match = !self.plugin_token.is_empty()
            && crate::crypto::ct_eq(self.plugin_token.as_bytes(), token.as_bytes());
        if env_match {
            let Ok(conn) = self.db.try_conn() else {
                return None;
            };
            return db::superadmin(&conn)
                .ok()
                .flatten()
                .map(|a| (a.role, String::new()));
        }
        // 插件 Token 是受限角色，不是 owner。
        if plugin_match {
            return Some(("plugin".to_string(), String::new()));
        }
        let Ok(conn) = self.db.try_conn() else {
            return None;
        };
        db::session_lookup(&conn, token)
            .ok()
            .flatten()
            .map(|s| (s.admin.role, s.csrf_token))
    }

    pub async fn purge_sessions(&self) {
        let Ok(conn) = self.db.try_conn() else {
            tracing::warn!("session purge skipped: database pool unavailable");
            return;
        };
        let _ = db::purge_expired_sessions(&conn);
    }

    pub fn publish(&self, event: InstanceEvent) {
        let _ = self.events.send(event);
    }

    pub fn spawn_event_applier(self: &Arc<Self>) {
        let state = Arc::clone(self);
        let mut rx = self.events.subscribe();
        tokio::spawn(async move {
            loop {
                match rx.recv().await {
                    Ok(event) => {
                        instance::apply_event(&state, &event).await;
                        if let InstanceEvent::Log { instance_id, line } = &event {
                            let mut buffers = state.log_buffers.write().await;
                            let buf = buffers
                                .entry(instance_id.clone())
                                .or_insert_with(VecDeque::new);
                            buf.push_back(line.clone());
                            while buf.len() > LOG_BUFFER {
                                buf.pop_front();
                            }
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                        instance::recover_stale_statuses(&state).await;
                        continue;
                    }
                    Err(_) => break,
                }
            }
        });
    }

    pub fn spawn_scheduler(self: &Arc<Self>) {
        let state = Arc::clone(self);
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(std::time::Duration::from_secs(15));
            loop {
                interval.tick().await;
                instance::run_due_schedules(&state).await;
            }
        });
    }

    pub fn spawn_reconciler(self: &Arc<Self>) {
        let state = Arc::clone(self);
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(std::time::Duration::from_secs(10));
            loop {
                interval.tick().await;
                instance::reconcile_local(&state).await;
            }
        });
    }

    pub async fn persist(&self) -> anyhow::Result<()> {
        // Serialize before taking a snapshot, so older snapshots cannot overwrite newer ones.
        let _persist = self.persist_lock.lock().await;
        let result = self.persist_snapshot().await;
        if let Err(ref error) = result {
            tracing::error!(%error, "failed to persist control state");
        }
        result
    }

    pub(crate) async fn persist_snapshot(&self) -> anyhow::Result<()> {
        let guard = self.instances.read().await;
        let instances: Vec<Instance> = guard.values().map(|i| i.persist_snapshot()).collect();
        drop(guard);
        let schedules = self.schedules.read().await.clone();
        self.commit_snapshot(instances, &schedules)
    }

    // Hold both locks through the commit. No await between COMMIT and publishing the new list.
    pub(crate) async fn update_schedules<T>(
        &self,
        edit: impl FnOnce(&mut Vec<Schedule>) -> anyhow::Result<T>,
    ) -> anyhow::Result<T> {
        let _persist = self.persist_lock.lock().await;
        let instances = self
            .instances
            .read()
            .await
            .values()
            .map(Instance::persist_snapshot)
            .collect();
        let mut current = self.schedules.write().await;
        let mut next = current.clone();
        let result = edit(&mut next)?;
        self.commit_snapshot(instances, &next)?;
        *current = next;
        Ok(result)
    }

    pub(crate) async fn remove_instance_and_schedules(&self, id: &str) -> anyhow::Result<()> {
        let _persist = self.persist_lock.lock().await;
        let mut instances = self.instances.write().await;
        anyhow::ensure!(instances.contains_key(id), "instance not found");
        let mut schedules = self.schedules.write().await;
        let remaining = instances
            .values()
            .filter(|i| i.id != id)
            .map(Instance::persist_snapshot)
            .collect();
        let next: Vec<_> = schedules
            .iter()
            .filter(|s| s.instance_id != id)
            .cloned()
            .collect();
        self.commit_snapshot(remaining, &next)?;
        instances.remove(id);
        *schedules = next;
        Ok(())
    }

    fn commit_snapshot(
        &self,
        instances: Vec<Instance>,
        schedules: &[Schedule],
    ) -> anyhow::Result<()> {
        {
            let conn = self.db.try_conn().map_err(anyhow::Error::from)?;
            let tx = conn.unchecked_transaction()?;
            db::replace_instances_in(&tx, &instances)?;
            crate::units::sync_snapshot_in(&tx, &instances, schedules)?;
            db::store_schedules(&tx, schedules)?;
            tx.commit()?;
        }

        if self.db.kind() != crate::db_backend::DatabaseKind::Sqlite {
            return Ok(());
        }

        // The database is authoritative after migration. A stale mirror must never
        // cause a committed mutation to be reported as failed or rolled back.
        if let Err(error) = self.write_state_mirror(PersistedState {
            instances,
            schedules: schedules.to_vec(),
        }) {
            tracing::warn!(%error, "database committed, failed to refresh state.json");
        }
        Ok(())
    }

    fn write_state_mirror(&self, snapshot: PersistedState) -> anyhow::Result<()> {
        let path = &self.state_path;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let raw = serde_json::to_string_pretty(&snapshot)?;
        let tmp = path.with_extension(format!("json.tmp-{}", uuid::Uuid::new_v4().simple()));
        fs::write(&tmp, raw)?;
        restrict_state_file(&tmp);
        if let Err(error) = fs::rename(&tmp, path) {
            let _ = fs::remove_file(&tmp);
            return Err(error.into());
        }
        restrict_state_file(path);
        Ok(())
    }

    pub async fn recent_logs(&self, id: &str) -> Vec<LogLine> {
        self.log_buffers
            .read()
            .await
            .get(id)
            .map(|b| b.iter().cloned().collect())
            .unwrap_or_default()
    }

    pub async fn recent_metrics(&self, id: &str) -> Vec<instance::MetricSample> {
        self.metric_history
            .read()
            .await
            .get(id)
            .map(|b| b.iter().cloned().collect())
            .unwrap_or_default()
    }
}

/// Builds an isolated `AppState` for integration tests: fresh temp-dir SQLite
/// pool, no env lookups, no plugin host, no persisted `state.json`.
#[cfg(test)]
pub(crate) async fn test_state(db_path: &std::path::Path) -> SharedState {
    test_state_with_tokens(db_path, None, "").await
}

/// Same as [`test_state`], but lets tests install machine tokens so the real
/// auth middleware (owner vs restricted plugin token) can be exercised.
#[cfg(test)]
pub(crate) async fn test_state_with_tokens(
    db_path: &std::path::Path,
    env_api_token: Option<&str>,
    plugin_token: &str,
) -> SharedState {
    let (events, _) = broadcast::channel(2048);
    let db = crate::db::pool_at(db_path).expect("test db pool");
    {
        let conn = db.get().expect("db pool");
        crate::db::ensure_local_node(&conn).expect("ensure local node");
    }
    Arc::new(AppState {
        instances: RwLock::new(HashMap::new()),
        lifecycle_locks: std::sync::Mutex::new(HashMap::new()),
        placement_lock: Mutex::new(()),
        persist_lock: Arc::default(),
        setup_lock: Arc::default(),
        state_path: db_path.with_file_name("state.json"),
        scheduler_tick: Mutex::default(),
        schedules: RwLock::new(Vec::new()),
        events,
        log_buffers: RwLock::new(HashMap::new()),
        metric_history: RwLock::new(HashMap::new()),
        db,
        agents: Mutex::new(HashMap::new()),
        http: reqwest::Client::new(),
        ops: OpsRuntime::new(),
        feed: RwLock::new(VecDeque::new()),
        node_live: RwLock::new(HashMap::new()),
        unit_runtime: RwLock::new(HashMap::new()),
        plugin_host: String::new(),
        plugin_token: plugin_token.to_string(),
        plugins: std::sync::Mutex::new(crate::plugin_bridge::PluginRegistry::default()),
        plane: OnceLock::new(),
        env_api_token: env_api_token.map(str::to_string),
        env_webhook_url: None,
        bind: "127.0.0.1:0".into(),
        login_workers: Arc::new(tokio::sync::Semaphore::new(4)),
        login_limiter: std::sync::Arc::new(crate::hardening::RateLimiter::new(
            crate::hardening::RateRule::new(5.0, 0.2),
        )),
    })
}

fn restrict_state_file(path: &std::path::Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(meta) = fs::metadata(path) {
            let mut perms = meta.permissions();
            perms.set_mode(0o600);
            let _ = fs::set_permissions(path, perms);
        }
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
}

fn hydrate_state(
    db: &crate::db_backend::Connection,
) -> anyhow::Result<(HashMap<String, Instance>, Vec<Schedule>)> {
    let mut instances: HashMap<_, _> = db::load_instances(db)?
        .into_iter()
        .map(|instance| (instance.id.clone(), instance))
        .collect();
    if let Some(schedules) = db::load_schedules(db)? {
        return Ok((instances, schedules));
    }
    let schedules = if db.kind() == crate::db_backend::DatabaseKind::Sqlite {
        let (legacy_instances, schedules) = load_from_disk()?;
        if instances.is_empty() {
            instances = legacy_instances;
        }
        schedules
    } else {
        Vec::new()
    };
    let tx = db.unchecked_transaction()?;
    db::replace_instances_in(
        &tx,
        &instances
            .values()
            .map(Instance::persist_snapshot)
            .collect::<Vec<_>>(),
    )?;
    db::store_schedules(&tx, &schedules)?;
    tx.commit()?;
    Ok((instances, schedules))
}

fn load_from_disk() -> anyhow::Result<(HashMap<String, Instance>, Vec<Schedule>)> {
    let path = state_path();
    if !path.exists() {
        return Ok((HashMap::new(), Vec::new()));
    }
    let raw = fs::read_to_string(path)?;
    let persisted: PersistedState = serde_json::from_str(&raw)?;
    let mut map = HashMap::new();
    for mut inst in persisted.instances {
        inst.process = None;
        inst.last_metrics = None;
        inst.last_players.clear();
        if inst.spec.node_id.is_empty() {
            inst.spec.node_id = "local".into();
        }
        if inst.generation == 0 {
            inst.generation = 1;
        }
        map.insert(inst.id.clone(), inst);
    }
    Ok((map, persisted.schedules))
}
