use crate::db_backend::{Connection, DatabaseKind, params};
use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{
    Arc, OnceLock, RwLock,
    atomic::{AtomicUsize, Ordering},
};
use std::time::{Duration, Instant};

#[derive(Clone, Deserialize, Serialize)]
pub struct DatabaseConfig {
    pub kind: DatabaseKind,
    #[serde(default)]
    pub primary_url: String,
    #[serde(default)]
    pub standby_url: String,
}

impl DatabaseConfig {
    pub fn validate(&self) -> anyhow::Result<()> {
        if self.kind == DatabaseKind::Sqlite {
            anyhow::ensure!(
                self.primary_url.is_empty() && self.standby_url.is_empty(),
                "SQLite uses a local database file"
            );
            return Ok(());
        }
        let primary = parse_url(self.kind, &self.primary_url)?;
        if !self.standby_url.is_empty() {
            let standby = parse_url(self.kind, &self.standby_url)?;
            anyhow::ensure!(
                primary.path() == standby.path(),
                "主库与备库必须使用相同的数据库名称"
            );
            let port = if self.kind == DatabaseKind::Postgresql {
                5432
            } else {
                3306
            };
            anyhow::ensure!(
                (primary.host_str(), primary.port().unwrap_or(port))
                    != (standby.host_str(), standby.port().unwrap_or(port)),
                "主库和备库地址必须不同"
            );
        }
        Ok(())
    }
}

fn parse_url(kind: DatabaseKind, value: &str) -> anyhow::Result<reqwest::Url> {
    let url = reqwest::Url::parse(value).map_err(|_| anyhow::anyhow!("数据库连接地址格式无效"))?;
    let valid_scheme = match kind {
        DatabaseKind::Postgresql => matches!(url.scheme(), "postgres" | "postgresql"),
        DatabaseKind::Mysql => url.scheme() == "mysql",
        DatabaseKind::Sqlite => false,
    };
    anyhow::ensure!(
        valid_scheme
            && url.host_str().is_some()
            && !url.username().is_empty()
            && !url.path().trim_matches('/').is_empty(),
        "数据库连接地址需要包含正确协议、主机、用户名和数据库名称"
    );
    Ok(url)
}

#[derive(Clone, Deserialize, Serialize)]
struct StoredConfig {
    database: DatabaseConfig,
    cluster_id: String,
}

fn config_path() -> PathBuf {
    cocktail_shared::paths::data_dir().join("database.json")
}

fn config_key(path: &Path, create: bool) -> anyhow::Result<[u8; 32]> {
    let key_path = path.with_file_name(".database.key");
    if std::fs::symlink_metadata(&key_path).is_ok_and(|meta| meta.file_type().is_symlink()) {
        anyhow::bail!("数据库配置密钥不能是符号链接");
    }
    if !key_path.exists() && create {
        std::fs::create_dir_all(key_path.parent().unwrap())?;
        let mut file = tempfile::NamedTempFile::new_in(key_path.parent().unwrap())?;
        file.write_all(&crate::crypto::random_bytes(32))?;
        file.as_file().sync_all()?;
        if let Err(e) = file.persist_noclobber(&key_path) {
            if e.error.kind() != std::io::ErrorKind::AlreadyExists {
                return Err(e.error.into());
            }
        }
    }
    std::fs::read(&key_path)?
        .try_into()
        .map_err(|_| anyhow::anyhow!("数据库配置密钥无效"))
}

fn save_config(path: &Path, config: &StoredConfig) -> anyhow::Result<()> {
    let key = config_key(path, true)?;
    let nonce: [u8; 12] = crate::crypto::random_bytes(12).try_into().unwrap();
    let ciphertext = crate::crypto::aead_encrypt(
        &key,
        &nonce,
        b"cocktail-database-config",
        &serde_json::to_vec(config)?,
    );
    let mut file = tempfile::NamedTempFile::new_in(path.parent().unwrap())?;
    serde_json::to_writer(
        &mut file,
        &serde_json::json!({"version":1,"nonce":crate::crypto::hex(&nonce),"ciphertext":crate::crypto::hex(&ciphertext)}),
    )?;
    file.as_file().sync_all()?;
    file.persist(path)?;
    Ok(())
}

fn load_config(path: &Path) -> anyhow::Result<Option<StoredConfig>> {
    if std::fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink()) {
        anyhow::bail!("数据库配置不能是符号链接");
    }
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            anyhow::ensure!(
                !path.with_file_name(".database.key").exists(),
                "数据库配置缺失，请恢复 database.json，避免重新初始化到 SQLite"
            );
            return Ok(None);
        }
        Err(e) => return Err(e.into()),
    };
    let value: serde_json::Value = serde_json::from_slice(&bytes)?;
    anyhow::ensure!(value["version"].as_u64() == Some(1), "未知数据库配置版本");
    let nonce: [u8; 12] = crate::crypto::unhex(value["nonce"].as_str().unwrap_or_default())
        .and_then(|bytes| bytes.try_into().ok())
        .ok_or_else(|| anyhow::anyhow!("数据库配置损坏"))?;
    let ciphertext = crate::crypto::unhex(value["ciphertext"].as_str().unwrap_or_default())
        .ok_or_else(|| anyhow::anyhow!("数据库配置损坏"))?;
    let key = config_key(path, false)?;
    let plain = crate::crypto::aead_decrypt(&key, &nonce, b"cocktail-database-config", &ciphertext)
        .ok_or_else(|| anyhow::anyhow!("无法解密数据库配置"))?;
    let config: StoredConfig = serde_json::from_slice(&plain)?;
    config.database.validate()?;
    Ok(Some(config))
}

struct Endpoints {
    config: StoredConfig,
    active: AtomicUsize,
    switch_lock: std::sync::Mutex<()>,
    hint_path: Option<PathBuf>,
}

impl Endpoints {
    fn new(config: StoredConfig, config_file: Option<&Path>) -> Self {
        let hint_path = config_file.map(|file| file.with_file_name("database-writer.json"));
        let active = hint_path
            .as_ref()
            .and_then(|path| std::fs::read(path).ok())
            .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
            .filter(|hint| hint["cluster_id"].as_str() == Some(&config.cluster_id))
            .and_then(|hint| hint["endpoint"].as_u64())
            .filter(|index| *index == 1 && !config.database.standby_url.is_empty())
            .unwrap_or(0) as usize;
        Self {
            config,
            active: AtomicUsize::new(active),
            switch_lock: std::sync::Mutex::new(()),
            hint_path,
        }
    }

    fn select(&self, preferred: usize, index: usize) -> bool {
        let _guard = self.switch_lock.lock().unwrap_or_else(|e| e.into_inner());
        let current = self.active.load(Ordering::Acquire);
        if current != preferred && current != index {
            return false;
        }
        if current != index {
            if let Some(path) = &self.hint_path {
                let result = (|| -> anyhow::Result<()> {
                    let mut file = tempfile::NamedTempFile::new_in(path.parent().unwrap())?;
                    serde_json::to_writer(
                        &mut file,
                        &serde_json::json!({"cluster_id": self.config.cluster_id, "endpoint": index}),
                    )?;
                    file.as_file().sync_all()?;
                    file.persist(path)?;
                    Ok(())
                })();
                if let Err(error) = result {
                    tracing::warn!(%error, "could not persist database writer selection");
                }
            }
            self.active.store(index, Ordering::Release);
            tracing::warn!(endpoint = index, "database writer switched");
        }
        true
    }
}

#[derive(Clone)]
enum Source {
    Sqlite(PathBuf),
    Remote(Arc<Endpoints>),
}

#[derive(Clone)]
pub struct Manager {
    source: Source,
}

pub type DbConn = r2d2::PooledConnection<Manager>;
type Pool = r2d2::Pool<Manager>;

fn cluster_id(conn: &Connection) -> rusqlite::Result<Option<String>> {
    conn.query_row(
        "SELECT cluster_id FROM cocktail_db_identity WHERE id = 1",
        [],
        |row| row.get(0),
    )
    .optional()
}

fn verify_writer(conn: &Connection, expected: &str) -> rusqlite::Result<()> {
    if !conn.writable()? || cluster_id(conn)?.as_deref() != Some(expected) {
        return Err(unavailable(
            "database endpoint is not a writable member of the configured cluster",
        ));
    }
    Ok(())
}

fn unavailable(message: &str) -> rusqlite::Error {
    rusqlite::Error::ToSqlConversionFailure(Box::new(std::io::Error::other(message.to_string())))
}

impl r2d2::ManageConnection for Manager {
    type Connection = Connection;
    type Error = rusqlite::Error;

    fn connect(&self) -> rusqlite::Result<Connection> {
        match &self.source {
            Source::Sqlite(path) => {
                let conn = Connection::open(path)?;
                conn.init_sqlite()?;
                Ok(conn)
            }
            Source::Remote(endpoints) => {
                let config = &endpoints.config.database;
                let urls = [&config.primary_url, &config.standby_url];
                let preferred = endpoints.active.load(Ordering::Acquire);
                for index in [preferred, 1 - preferred] {
                    if urls[index].is_empty() {
                        continue;
                    }
                    let Ok(conn) = Connection::remote(config.kind, urls[index], index) else {
                        continue;
                    };
                    if verify_writer(&conn, &endpoints.config.cluster_id).is_err() {
                        continue;
                    }
                    // Only switch if another checkout has not already selected a different writer.
                    if endpoints.select(preferred, index) {
                        return Ok(conn);
                    }
                }
                Err(unavailable("no writable database endpoint available"))
            }
        }
    }

    fn is_valid(&self, conn: &mut Connection) -> rusqlite::Result<()> {
        match &self.source {
            Source::Sqlite(_) => conn.query_row("SELECT 1", [], |_| Ok(())),
            Source::Remote(endpoints) => {
                if conn.endpoint() != endpoints.active.load(Ordering::Acquire) {
                    return Err(unavailable(
                        "database connection belongs to an inactive endpoint",
                    ));
                }
                verify_writer(conn, &endpoints.config.cluster_id)
            }
        }
    }

    fn has_broken(&self, _: &mut Connection) -> bool {
        false
    }
}

struct Binding {
    pool: Pool,
    audit: Pool,
    remote: Option<Arc<Endpoints>>,
}

#[derive(Clone)]
pub struct DbPool {
    binding: Arc<RwLock<Binding>>,
    path: PathBuf,
}

impl DbPool {
    pub fn get(&self) -> std::result::Result<DbConn, r2d2::Error> {
        let pool = self
            .binding
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .pool
            .clone();
        pool.get()
    }

    pub fn audit_get(&self) -> std::result::Result<DbConn, r2d2::Error> {
        let pool = self
            .binding
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .audit
            .clone();
        pool.get()
    }

    pub fn kind(&self) -> DatabaseKind {
        self.binding
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .remote
            .as_ref()
            .map(|r| r.config.database.kind)
            .unwrap_or(DatabaseKind::Sqlite)
    }

    pub fn redundant(&self) -> bool {
        self.binding
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .remote
            .as_ref()
            .is_some_and(|r| !r.config.database.standby_url.is_empty())
    }

    pub fn active_endpoint(&self) -> &'static str {
        match self
            .binding
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .remote
            .as_ref()
        {
            Some(r) if r.active.load(Ordering::Acquire) == 1 => "standby",
            Some(_) => "primary",
            None => "local",
        }
    }

    pub fn configure(&self, config: DatabaseConfig) -> anyhow::Result<()> {
        config.validate()?;
        let existing_kind = self.kind();
        if existing_kind != DatabaseKind::Sqlite {
            anyhow::ensure!(
                existing_kind == config.kind,
                "数据库已配置，无法在初始化时切换到其他类型"
            );
            if !config.primary_url.is_empty() {
                let binding = self.binding.read().unwrap_or_else(|e| e.into_inner());
                let stored = &binding.remote.as_ref().unwrap().config.database;
                anyhow::ensure!(
                    stored.primary_url == config.primary_url
                        && stored.standby_url == config.standby_url,
                    "数据库已配置，请使用当前数据库完成初始化"
                );
            }
            return Ok(());
        }
        if config.kind == DatabaseKind::Sqlite {
            return Ok(());
        }
        let conn = self.get()?;
        anyhow::ensure!(
            crate::db::superadmin(&conn)?.is_none() && crate::db::load_instances(&conn)?.is_empty(),
            "已有数据库记录，请先完成数据迁移"
        );
        drop(conn);
        let stored = initialize(config)?;
        let binding = remote_binding(stored.clone(), Some(&self.path))?;
        save_config(&self.path, &stored)?;
        *self.binding.write().unwrap_or_else(|e| e.into_inner()) = binding;
        Ok(())
    }
}

fn build_pool(manager: Manager) -> anyhow::Result<Pool> {
    Ok(r2d2::Pool::builder()
        .max_size(16)
        .min_idle(Some(1))
        .connection_timeout(Duration::from_secs(12))
        .build(manager)?)
}

fn build_audit_pool(manager: Manager) -> anyhow::Result<Pool> {
    // Audit calls may run while their caller holds a regular connection.
    Ok(r2d2::Pool::builder()
        .max_size(4)
        .min_idle(Some(0))
        .connection_timeout(Duration::from_secs(5))
        .build(manager)?)
}

fn remote_binding(stored: StoredConfig, config_file: Option<&Path>) -> anyhow::Result<Binding> {
    let endpoints = Arc::new(Endpoints::new(stored, config_file));
    let manager = Manager {
        source: Source::Remote(endpoints.clone()),
    };
    let pool = build_pool(manager.clone())?;
    Ok(Binding {
        pool,
        audit: build_audit_pool(manager)?,
        remote: Some(endpoints),
    })
}

pub fn pool_at(path: &Path) -> anyhow::Result<DbPool> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let manager = Manager {
        source: Source::Sqlite(path.to_path_buf()),
    };
    let binding = Binding {
        pool: build_pool(manager.clone())?,
        audit: build_audit_pool(manager)?,
        remote: None,
    };
    {
        let conn = binding.pool.get()?;
        crate::db::migrate(&conn)?;
    }
    crate::db::restrict_db_files(path);
    Ok(DbPool {
        binding: Arc::new(RwLock::new(binding)),
        path: path.with_file_name("database.json"),
    })
}

pub fn pool() -> anyhow::Result<DbPool> {
    static POOL: OnceLock<DbPool> = OnceLock::new();
    if let Some(pool) = POOL.get() {
        return Ok(pool.clone());
    }
    let path = config_path();
    let pool = if let Some(config) = load_config(&path)? {
        let binding = remote_binding(config, Some(&path))?;
        {
            let conn = binding.pool.get()?;
            crate::db::migrate(&conn)?;
        }
        DbPool {
            binding: Arc::new(RwLock::new(binding)),
            path,
        }
    } else {
        pool_at(&crate::db::db_path())?
    };
    let _ = POOL.set(pool);
    Ok(POOL.get().unwrap().clone())
}

pub fn has_saved_config() -> bool {
    config_path().exists()
}

fn primary(config: &DatabaseConfig) -> anyhow::Result<Connection> {
    let conn = Connection::remote(config.kind, &config.primary_url, 0)?;
    anyhow::ensure!(conn.writable()?, "主数据库当前不可写");
    Ok(conn)
}

fn standby(config: &DatabaseConfig) -> anyhow::Result<Option<Connection>> {
    if config.standby_url.is_empty() {
        return Ok(None);
    }
    let conn = Connection::remote(config.kind, &config.standby_url, 1)?;
    anyhow::ensure!(
        !conn.writable()?,
        "备数据库必须处于只读复制状态，避免双主写入"
    );
    Ok(Some(conn))
}

pub fn test_connection(config: &DatabaseConfig) -> anyhow::Result<()> {
    config.validate()?;
    if config.kind != DatabaseKind::Sqlite {
        primary(config)?;
        standby(config)?;
    }
    Ok(())
}

fn initialize(config: DatabaseConfig) -> anyhow::Result<StoredConfig> {
    let primary = primary(&config)?;
    let standby = standby(&config)?;
    let scope = if config.kind == DatabaseKind::Postgresql {
        "current_schema()"
    } else {
        "DATABASE()"
    };
    let tables: i64 = primary.query_row(&format!("SELECT COUNT(*) FROM information_schema.tables WHERE table_schema={scope} AND table_type='BASE TABLE'"), [], |r| r.get(0))?;
    let known: i64 = primary.query_row(&format!("SELECT COUNT(*) FROM information_schema.tables WHERE table_schema={scope} AND table_name='cocktail_db_identity'"), [], |r| r.get(0))?;
    anyhow::ensure!(
        tables == 0 || known == 1,
        "请选择专用空数据库，避免修改已有业务表"
    );
    if known == 1 {
        let admins_table: i64 = primary.query_row(&format!("SELECT COUNT(*) FROM information_schema.tables WHERE table_schema={scope} AND table_name='admins'"), [], |r| r.get(0))?;
        if admins_table != 0 {
            anyhow::ensure!(
                crate::db::superadmin(&primary)?.is_none(),
                "目标数据库已有管理员，不能重复初始化"
            );
        }
    }
    // Mark a dedicated database before running migrations so a partially
    // completed installation can safely retry its own migrations.
    primary.execute("CREATE TABLE IF NOT EXISTS cocktail_db_identity (id BIGINT PRIMARY KEY CHECK (id = 1), cluster_id VARCHAR(64) NOT NULL)", [])?;
    crate::db::migrate(&primary)?;
    anyhow::ensure!(
        crate::db::superadmin(&primary)?.is_none()
            && crate::db::load_instances(&primary)?.is_empty(),
        "目标数据库已包含初始化的数据，请选择空数据库"
    );
    let id = if let Some(id) = cluster_id(&primary)? {
        id
    } else {
        let id = uuid::Uuid::new_v4().to_string();
        primary.execute(
            "INSERT INTO cocktail_db_identity (id, cluster_id) VALUES (1, ?1)",
            params![id],
        )?;
        id
    };
    if let Some(standby) = standby {
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            if cluster_id(&standby).ok().flatten().as_deref() == Some(&id) {
                break;
            }
            anyhow::ensure!(
                Instant::now() < deadline,
                "备库未同步主库的集群标识，请检查数据库复制配置"
            );
            std::thread::sleep(Duration::from_millis(350));
        }
    }
    crate::db::ensure_local_node(&primary)?;
    Ok(StoredConfig {
        database: config,
        cluster_id: id,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pg_config() -> DatabaseConfig {
        DatabaseConfig {
            kind: DatabaseKind::Postgresql,
            primary_url: "postgresql://user:secret-test-password@primary.example:5432/cocktail"
                .into(),
            standby_url: "postgresql://user:secret-test-password@standby.example:5432/cocktail"
                .into(),
        }
    }

    #[test]
    fn sqlite_audit_reader_can_open_during_a_write_transaction() {
        let directory = tempfile::tempdir().unwrap();
        let pool = pool_at(&directory.path().join("control.db")).unwrap();
        let conn = pool.get().unwrap();
        let _write = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .unwrap();
        assert!(crate::db::panel(&pool.audit_get().unwrap()).is_ok());
    }

    #[test]
    fn config_requires_distinct_cluster_hosts_and_matching_database() {
        let mut config = pg_config();
        assert!(config.validate().is_ok());
        config.standby_url = "postgresql://user:other@primary.example/cocktail".into();
        assert!(config.validate().is_err());
        config.standby_url = "postgresql://user:other@standby.example/other".into();
        assert!(config.validate().is_err());
        config.kind = DatabaseKind::Mysql;
        assert!(config.validate().is_err());
    }

    #[test]
    fn database_credentials_are_encrypted_and_wrong_key_fails_closed() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("database.json");
        let stored = StoredConfig {
            database: pg_config(),
            cluster_id: "cluster-1".into(),
        };
        save_config(&path, &stored).unwrap();
        assert!(
            !std::fs::read_to_string(&path)
                .unwrap()
                .contains("secret-test-password")
        );
        assert_eq!(
            load_config(&path).unwrap().unwrap().database.primary_url,
            stored.database.primary_url
        );
        std::fs::write(path.with_file_name(".database.key"), [0u8; 32]).unwrap();
        assert!(load_config(&path).is_err());
        std::fs::remove_file(&path).unwrap();
        assert!(load_config(&path).is_err());
    }

    fn exercise_remote(kind: DatabaseKind, url: String) {
        let config = DatabaseConfig {
            kind,
            primary_url: url.clone(),
            standby_url: String::new(),
        };
        test_connection(&config).unwrap();
        let directory = tempfile::tempdir().unwrap();
        let pool = pool_at(&directory.path().join("bootstrap.db")).unwrap();
        pool.configure(config).unwrap();
        let stored = load_config(&directory.path().join("database.json"))
            .unwrap()
            .unwrap();
        let binding = remote_binding(
            stored.clone(),
            Some(&directory.path().join("database.json")),
        )
        .unwrap();
        let conn = binding.pool.get().unwrap();
        crate::db::migrate(&conn).unwrap();
        let now = chrono::Utc::now().to_rfc3339();
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .unwrap();
        let admin = crate::db::insert_superadmin(&tx, "TestAdmin", "hash", &now).unwrap();
        let (token, _) = crate::auth::create_session(&tx, &admin).unwrap();
        tx.commit().unwrap();
        assert_eq!(
            crate::db::admin_by_username(&conn, "testadmin")
                .unwrap()
                .unwrap()
                .id,
            admin.id
        );
        assert!(crate::db::session_lookup(&conn, &token).unwrap().is_some());
        assert_eq!(
            crate::db::record_login_failure(&conn, "TESTADMIN", 300, 300).unwrap(),
            1
        );
        assert_eq!(
            crate::db::record_login_failure(&conn, "testadmin", 300, 300).unwrap(),
            2
        );
        crate::db::upsert_player(
            &conn,
            "instance",
            "PlayerOne",
            None,
            None,
            Some("world"),
            Some(12.5),
            &now,
            false,
            0,
        )
        .unwrap();
        crate::db::upsert_player(
            &conn,
            "instance",
            "playerone",
            None,
            None,
            None,
            None,
            &now,
            true,
            10,
        )
        .unwrap();
        let players = crate::db::list_players(&conn, "instance").unwrap();
        assert_eq!(players.len(), 1);
        assert_eq!(players[0].total_secs, 10);
        assert_eq!(
            crate::db::aggregate_leaderboard(&conn, 10).unwrap()[0].2,
            10
        );
        crate::db::insert_automation(
            &conn,
            &crate::db::AutomationRow {
                id: "automation-test".into(),
                instance_id: None,
                name: "automation".into(),
                enabled: true,
                condition: "test".into(),
                threshold: 1.5,
                duration_secs: 5,
                actions: vec!["test".into()],
                last_fired: None,
                created_at: now.clone(),
            },
        )
        .unwrap();
        assert_eq!(
            crate::db::list_automations(&conn, None).unwrap()[0].condition,
            "test"
        );
        {
            let tx = conn.transaction().unwrap();
            crate::db::insert_agent_node(&tx, "rollback", "Rollback", "hash").unwrap();
        }
        assert!(crate::db::get_node(&conn, "rollback").unwrap().is_none());
        crate::db::insert_agent_node(&conn, "agent-test", "Agent", "hash").unwrap();
        crate::db::touch_node(&conn, "agent-test", Some("host"), None, None).unwrap();
        assert_eq!(
            crate::db::get_node(&conn, "agent-test")
                .unwrap()
                .unwrap()
                .hostname
                .as_deref(),
            Some("host")
        );
        let schedule = crate::instance::Schedule {
            id: "schedule-test".into(),
            instance_id: "instance".into(),
            kind: crate::instance::ScheduleKind::Backup,
            every_secs: 60,
            command: None,
            enabled: true,
            next_run_at: chrono::Utc::now(),
        };
        crate::db::store_schedules(&conn, &[schedule]).unwrap();
        assert_eq!(
            crate::db::load_schedules(&conn).unwrap().unwrap()[0].id,
            "schedule-test"
        );
        crate::db::store_schedules(&conn, &[]).unwrap();
        assert!(
            crate::db::load_schedules(&conn)
                .unwrap()
                .unwrap()
                .is_empty()
        );
        let job = cocktail_unit::Job::new(
            "job-1",
            "service:demo",
            cocktail_unit::JobAction::Backup,
            1,
            "test-idempotency",
            None,
        );
        assert!(crate::jobs::insert(&conn, &job).unwrap());
        assert!(!crate::jobs::insert(&conn, &job).unwrap());
        assert_eq!(
            crate::jobs::list(
                &conn,
                &crate::jobs::JobFilter {
                    unit: None,
                    state: None,
                    limit: 10
                }
            )
            .unwrap()
            .len(),
            1
        );
        for i in 0..2 {
            crate::db::insert_audit(
                &conn,
                &crate::db::AuditRow {
                    at: now.clone(),
                    action: "db-test".into(),
                    instance_id: None,
                    actor: "TestAdmin".into(),
                    detail: serde_json::json!({"i":i}),
                },
            )
            .unwrap();
        }
        assert_eq!(
            crate::db::query_audit(&conn, 10, 0, Some("db-test"), None, Some("testadmin"), None)
                .unwrap()
                .1,
            2
        );
        assert_eq!(crate::db::prune_audit(&conn, 1).unwrap(), 1);
        assert_eq!(
            crate::db::query_audit(&conn, 10, 0, None, None, None, None)
                .unwrap()
                .1,
            1
        );
        // The original writer is now represented by an unreachable endpoint;
        // the promoted writer has the same durable cluster marker and data.
        let unavailable_url = match kind {
            DatabaseKind::Postgresql => "postgresql://test:test@127.0.0.1:1/cocktail",
            DatabaseKind::Mysql => "mysql://test:test@127.0.0.1:1/cocktail",
            DatabaseKind::Sqlite => unreachable!(),
        };
        let mut failover = stored;
        failover.database.primary_url = unavailable_url.into();
        failover.database.standby_url = url;
        let config_file = directory.path().join("database.json");
        let endpoints = Arc::new(Endpoints::new(failover.clone(), Some(&config_file)));
        let manager = Manager {
            source: Source::Remote(endpoints.clone()),
        };
        let promoted = r2d2::ManageConnection::connect(&manager).unwrap();
        assert_eq!(promoted.endpoint(), 1);
        assert_eq!(endpoints.active.load(Ordering::Acquire), 1);
        assert_eq!(
            Endpoints::new(failover.clone(), Some(&config_file))
                .active
                .load(Ordering::Acquire),
            1
        );
        assert!(
            crate::db::session_lookup(&promoted, &token)
                .unwrap()
                .is_some()
        );
        failover.cluster_id = "unrelated-cluster".into();
        let manager = Manager {
            source: Source::Remote(Arc::new(Endpoints::new(failover, None))),
        };
        assert!(r2d2::ManageConnection::connect(&manager).is_err());
    }

    #[test]
    #[ignore = "requires an empty PostgreSQL test database"]
    fn postgres_integration() {
        exercise_remote(
            DatabaseKind::Postgresql,
            std::env::var("COCKTAIL_TEST_POSTGRES_URL").expect("COCKTAIL_TEST_POSTGRES_URL"),
        );
    }

    #[test]
    #[ignore = "requires an empty MySQL 8 test database"]
    fn mysql_integration() {
        exercise_remote(
            DatabaseKind::Mysql,
            std::env::var("COCKTAIL_TEST_MYSQL_URL").expect("COCKTAIL_TEST_MYSQL_URL"),
        );
    }

    #[test]
    #[ignore = "requires a dedicated local PostgreSQL primary and physical standby"]
    fn postgres_physical_failover() {
        let config = DatabaseConfig {
            kind: DatabaseKind::Postgresql,
            primary_url: std::env::var("COCKTAIL_TEST_PG_HA_PRIMARY_URL").unwrap(),
            standby_url: std::env::var("COCKTAIL_TEST_PG_HA_STANDBY_URL").unwrap(),
        };
        let pg_ctl = std::env::var("COCKTAIL_TEST_PG_CTL").unwrap();
        let primary_dir = std::env::var("COCKTAIL_TEST_PG_PRIMARY_DIR").unwrap();
        let standby_dir = std::env::var("COCKTAIL_TEST_PG_STANDBY_DIR").unwrap();
        let directory = tempfile::tempdir().unwrap();
        let pool = pool_at(&directory.path().join("bootstrap.db")).unwrap();
        pool.configure(config.clone()).unwrap();
        let conn = pool.get().unwrap();
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .unwrap();
        let admin = crate::db::insert_superadmin(
            &tx,
            "ReplicationAdmin",
            "hash",
            &chrono::Utc::now().to_rfc3339(),
        )
        .unwrap();
        let (token, _) = crate::auth::create_session(&tx, &admin).unwrap();
        tx.commit().unwrap();
        drop(conn);
        let standby = Connection::remote(DatabaseKind::Postgresql, &config.standby_url, 1).unwrap();
        let deadline = Instant::now() + Duration::from_secs(15);
        while crate::db::session_lookup(&standby, &token)
            .unwrap()
            .is_none()
        {
            assert!(
                Instant::now() < deadline,
                "standby did not replicate the login session"
            );
            std::thread::sleep(Duration::from_millis(250));
        }
        assert!(!standby.writable().unwrap());
        drop(standby);
        assert!(
            std::process::Command::new(&pg_ctl)
                .args(["-D", &primary_dir, "-m", "fast", "-w", "stop"])
                .status()
                .unwrap()
                .success()
        );
        assert!(
            std::process::Command::new(&pg_ctl)
                .args(["-D", &standby_dir, "-w", "promote"])
                .status()
                .unwrap()
                .success()
        );
        let conn = pool.get().unwrap();
        assert_eq!(pool.active_endpoint(), "standby");
        assert!(crate::db::session_lookup(&conn, &token).unwrap().is_some());
        crate::db::insert_agent_node(&conn, "post-failover", "Promoted writer", "hash").unwrap();
        let stored = load_config(&directory.path().join("database.json"))
            .unwrap()
            .unwrap();
        let restarted =
            remote_binding(stored, Some(&directory.path().join("database.json"))).unwrap();
        let conn = restarted.pool.get().unwrap();
        assert_eq!(conn.endpoint(), 1);
        assert!(
            crate::db::get_node(&conn, "post-failover")
                .unwrap()
                .is_some()
        );
    }
}
