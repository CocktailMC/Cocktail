use crate::db_backend::{Connection, DatabaseKind, OptionalExtension, Row, Transaction, params};
#[cfg(test)]
pub use crate::db_config::pool_at;
pub use crate::db_config::{DbConn, DbPool, pool};
use std::path::{Path, PathBuf};

pub fn db_path() -> PathBuf {
    cocktail_shared::paths::data_dir().join("cocktail.db")
}

/// Older releases kept metadata in the default directory even when instances
/// lived under a custom root. Avoid creating an empty database for that layout.
pub fn check_legacy_data_layout() -> anyhow::Result<()> {
    if crate::db_config::has_saved_config() {
        return Ok(());
    }
    let legacy = Path::new("data").join("cocktail.db");
    let target = db_path();
    if target.exists() || !legacy.exists() {
        return Ok(());
    }
    let conn = Connection::open_with_flags(&legacy, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let instances = load_instances(&conn)?;
    anyhow::ensure!(
        !instances.iter().any(
            |instance| crate::instance::is_local_node(&instance.spec.node_id)
                && crate::instance::files::workdir_within_root(&instance.spec.workdir)
        ),
        "existing instances use COCKTAIL_DATA_DIR but their database is in {}; stop both services and migrate the database, state, keys and other data into {} before starting",
        legacy.display(),
        cocktail_shared::paths::data_dir().display()
    );
    tracing::warn!(legacy = %legacy.display(), target = %target.display(), "creating a new database under COCKTAIL_DATA_DIR; existing default database remains separate");
    Ok(())
}

#[derive(Debug)]
pub struct PoolUnavailable {
    pub detail: String,
}

impl std::fmt::Display for PoolUnavailable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "database pool unavailable: {}", self.detail)
    }
}

impl std::error::Error for PoolUnavailable {}

pub trait TryConn {
    fn try_conn(&self) -> Result<DbConn, PoolUnavailable>;
}

impl TryConn for DbPool {
    fn try_conn(&self) -> Result<DbConn, PoolUnavailable> {
        self.get().map_err(|e| PoolUnavailable {
            detail: e.to_string(),
        })
    }
}

pub fn open() -> anyhow::Result<DbConn> {
    Ok(pool()?.get()?)
}

pub(crate) fn restrict_db_files(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut targets = vec![path.to_path_buf()];
        let mut wal = path.as_os_str().to_owned();
        wal.push("-wal");
        targets.push(std::path::PathBuf::from(wal));
        let mut shm = path.as_os_str().to_owned();
        shm.push("-shm");
        targets.push(std::path::PathBuf::from(shm));
        for target in targets {
            if let Ok(meta) = std::fs::metadata(&target) {
                let mut perms = meta.permissions();
                perms.set_mode(0o600);
                let _ = std::fs::set_permissions(&target, perms);
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
}

// Pre-snapshot databases used metadata-only instances and one row per failed login.
// Keep the old tables for recovery. Never guess a launch configuration from a name.
fn migrate_sqlite_schema(conn: &Connection, schema: &str) -> rusqlite::Result<()> {
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let columns = |table: &str| -> rusqlite::Result<Vec<String>> {
        let mut stmt = tx.prepare(&format!("PRAGMA table_info({table})"))?;
        stmt.query_map([], |row| row.get(1))?.collect()
    };
    let instances = columns("instances")?;
    if !instances.is_empty() && !instances.iter().any(|c| c == "payload") {
        let populated: bool =
            tx.query_row("SELECT EXISTS(SELECT 1 FROM instances)", [], |r| r.get(0))?;
        if populated || instances != ["id", "name", "kind", "created_at"] {
            return Err(rusqlite::Error::InvalidParameterName(
                "legacy instances missing payload: back up data and migrate instance configurations with the previous version before upgrading".into(),
            ));
        }
        tx.execute_batch("ALTER TABLE instances RENAME TO instances_legacy_metadata")?;
    }
    let attempts = columns("login_attempts")?;
    let legacy_attempts = attempts == ["id", "username", "at"];
    if legacy_attempts {
        tx.execute_batch("ALTER TABLE login_attempts RENAME TO login_attempts_legacy_events")?;
    }
    tx.execute_batch(schema)?;
    if legacy_attempts {
        tx.execute_batch("INSERT INTO login_attempts(username, fails, first_at)
            SELECT username, COUNT(*), MIN(at) FROM login_attempts_legacy_events GROUP BY username COLLATE NOCASE")?;
    }
    ensure_column(&tx, "audit_log", "instance_id", "TEXT")?;
    ensure_column(&tx, "audit_log", "actor", "TEXT NOT NULL DEFAULT 'legacy'")?;
    ensure_column(&tx, "audit_log", "detail", "TEXT NOT NULL DEFAULT ''")?;
    tx.commit()
}

pub(crate) fn migrate(conn: &Connection) -> rusqlite::Result<()> {
    let schema = r#"
        CREATE TABLE IF NOT EXISTS panel_settings (
            id INTEGER PRIMARY KEY CHECK (id = 1),
            panel_name TEXT NOT NULL,
            webhook_url TEXT
        );
        INSERT OR IGNORE INTO panel_settings (id, panel_name)
            VALUES (1, 'Cocktail Manager');

        CREATE TABLE IF NOT EXISTS admins (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            username TEXT NOT NULL UNIQUE COLLATE NOCASE,
            password_hash TEXT NOT NULL,
            role TEXT NOT NULL DEFAULT 'superadmin',
            created_at TEXT NOT NULL,
            totp_secret TEXT,
            totp_enabled INTEGER NOT NULL DEFAULT 0
        );

        CREATE TABLE IF NOT EXISTS sessions (
            token TEXT PRIMARY KEY,
            admin_id INTEGER NOT NULL REFERENCES admins(id) ON DELETE CASCADE,
            created_at TEXT NOT NULL,
            expires_at TEXT,
            csrf_token TEXT
        );

        CREATE TABLE IF NOT EXISTS login_attempts (
            username TEXT PRIMARY KEY COLLATE NOCASE,
            fails INTEGER NOT NULL DEFAULT 0,
            first_at TEXT NOT NULL,
            locked_until TEXT
        );

        CREATE TABLE IF NOT EXISTS nodes (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            kind TEXT NOT NULL,
            token_hash TEXT,
            hostname TEXT,
            os TEXT,
            arch TEXT,
            last_seen TEXT,
            created_at TEXT NOT NULL,
            protocol_version INTEGER NOT NULL DEFAULT 1,
            last_seq INTEGER NOT NULL DEFAULT 0
        );

        CREATE TABLE IF NOT EXISTS instances (
            id TEXT PRIMARY KEY,
            node_id TEXT NOT NULL,
            payload TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS netops_rules (
            id TEXT PRIMARY KEY,
            cidr TEXT NOT NULL,
            verdict TEXT NOT NULL,
            proto TEXT NOT NULL,
            port INTEGER,
            instance_id TEXT,
            ttl_secs INTEGER NOT NULL DEFAULT 0,
            expires_at TEXT,
            comment TEXT,
            firewall INTEGER NOT NULL DEFAULT 1,
            game_ban INTEGER NOT NULL DEFAULT 0,
            created_at TEXT NOT NULL,
            applied INTEGER NOT NULL DEFAULT 0,
            apply_error TEXT
        );

        CREATE TABLE IF NOT EXISTS player_profiles (
            instance_id TEXT NOT NULL,
            name TEXT NOT NULL COLLATE NOCASE,
            uuid TEXT,
            first_seen TEXT NOT NULL,
            last_seen TEXT NOT NULL,
            last_left TEXT,
            total_secs INTEGER NOT NULL DEFAULT 0,
            last_world TEXT,
            last_ping_ms REAL,
            last_ip TEXT,
            PRIMARY KEY (instance_id, name)
        );

        CREATE TABLE IF NOT EXISTS global_bans (
            id TEXT PRIMARY KEY,
            target TEXT NOT NULL COLLATE NOCASE,
            target_kind TEXT NOT NULL,
            reason TEXT NOT NULL,
            banned_by TEXT NOT NULL,
            banned_at TEXT NOT NULL,
            expires_at TEXT,
            instances TEXT NOT NULL DEFAULT '',
            active INTEGER NOT NULL DEFAULT 1,
            source TEXT NOT NULL DEFAULT 'panel'
        );

        CREATE INDEX IF NOT EXISTS idx_bans_target ON global_bans(target);

        CREATE TABLE IF NOT EXISTS tickets (
            id TEXT PRIMARY KEY,
            kind TEXT NOT NULL,
            state TEXT NOT NULL,
            player TEXT NOT NULL COLLATE NOCASE,
            instance_id TEXT NOT NULL DEFAULT '',
            subject TEXT NOT NULL,
            body TEXT NOT NULL,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL,
            handler TEXT,
            resolution TEXT NOT NULL DEFAULT '',
            notes TEXT NOT NULL DEFAULT '[]'
        );

        CREATE INDEX IF NOT EXISTS idx_tickets_state ON tickets(state);
        CREATE INDEX IF NOT EXISTS idx_tickets_player ON tickets(player);

        CREATE TABLE IF NOT EXISTS player_actions (
            id TEXT PRIMARY KEY,
            at TEXT NOT NULL,
            actor TEXT NOT NULL,
            instance_id TEXT NOT NULL,
            action TEXT NOT NULL,
            target TEXT NOT NULL COLLATE NOCASE,
            detail TEXT NOT NULL DEFAULT '',
            result TEXT NOT NULL DEFAULT ''
        );

        CREATE INDEX IF NOT EXISTS idx_actions_target ON player_actions(target);
        CREATE INDEX IF NOT EXISTS idx_actions_at ON player_actions(at DESC);

        CREATE TABLE IF NOT EXISTS audit_import_pending (
            id INTEGER PRIMARY KEY,
            prefix_len INTEGER NOT NULL,
            checksum TEXT NOT NULL
        );
        CREATE TABLE IF NOT EXISTS audit_log (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            at TEXT NOT NULL,
            action TEXT NOT NULL,
            instance_id TEXT,
            actor TEXT NOT NULL,
            detail TEXT NOT NULL
        );

        CREATE INDEX IF NOT EXISTS idx_audit_at ON audit_log(at DESC);

        CREATE TABLE IF NOT EXISTS automations (
            id TEXT PRIMARY KEY,
            instance_id TEXT,
            name TEXT NOT NULL,
            enabled INTEGER NOT NULL DEFAULT 1,
            condition TEXT NOT NULL,
            threshold REAL NOT NULL DEFAULT 0,
            duration_secs INTEGER NOT NULL DEFAULT 0,
            actions TEXT NOT NULL,
            last_fired TEXT,
            created_at TEXT NOT NULL
        );

        -- Cocktail System P1：Job 日志。字段按 RFC §7.2 预留，
        -- 当前 embedded 执行器只使用其中一部分。
        CREATE TABLE IF NOT EXISTS jobs (
            id              TEXT PRIMARY KEY,
            unit_id         TEXT,
            action          TEXT NOT NULL,
            generation      INTEGER NOT NULL,
            parent_id       TEXT,
            replica         INTEGER,
            state           TEXT NOT NULL,
            blocked_reason  TEXT,
            priority        INTEGER NOT NULL DEFAULT 100,
            node_id         TEXT,
            allocation_id   TEXT,
            idempotency_key TEXT NOT NULL,
            client_key      TEXT,
            attempts        INTEGER NOT NULL DEFAULT 0,
            max_attempts    INTEGER NOT NULL DEFAULT 3,
            deadline_at     TEXT,
            created_at      TEXT NOT NULL,
            started_at      TEXT,
            finished_at     TEXT,
            error           TEXT,
            result          TEXT,
            actor           TEXT,
            actor_role      TEXT,
            seq             INTEGER NOT NULL DEFAULT 0,
            UNIQUE (idempotency_key)
        );

        CREATE INDEX IF NOT EXISTS idx_jobs_state ON jobs(state, priority, created_at);
        CREATE INDEX IF NOT EXISTS idx_jobs_unit ON jobs(unit_id, created_at);

        CREATE TABLE IF NOT EXISTS job_deps (
            job_id     TEXT NOT NULL,
            depends_on TEXT NOT NULL,
            kind       TEXT NOT NULL,
            PRIMARY KEY (job_id, depends_on, kind)
        );

        CREATE TABLE IF NOT EXISTS job_events (
            seq     INTEGER PRIMARY KEY AUTOINCREMENT,
            at      TEXT NOT NULL,
            job_id  TEXT,
            unit_id TEXT,
            kind    TEXT NOT NULL,
            data    TEXT
        );

        CREATE INDEX IF NOT EXISTS idx_job_events_job ON job_events(job_id, seq);

        CREATE TABLE IF NOT EXISTS resource_locks (
            key         TEXT PRIMARY KEY,
            job_id      TEXT NOT NULL,
            acquired_at TEXT NOT NULL,
            expires_at  TEXT
        );

        -- Cocktail System P2：Unit 化资源。instances 仍是运行时投影，
        -- units 承载期望状态；插件可使用 kind = 'plugin.<id>' 扩展。
        CREATE TABLE IF NOT EXISTS units (
            id          TEXT PRIMARY KEY,
            kind        TEXT NOT NULL,
            name        TEXT NOT NULL,
            spec        TEXT NOT NULL,
            desired     TEXT NOT NULL DEFAULT 'inactive',
            generation  INTEGER NOT NULL DEFAULT 0,
            node_id     TEXT,
            driver      TEXT NOT NULL DEFAULT 'minecraft',
            labels      TEXT NOT NULL DEFAULT '{}',
            created_at  TEXT NOT NULL,
            updated_at  TEXT NOT NULL
        );

        CREATE INDEX IF NOT EXISTS idx_units_kind ON units(kind, desired);
        CREATE INDEX IF NOT EXISTS idx_units_node ON units(node_id);

        CREATE TABLE IF NOT EXISTS unit_state (
            unit_id       TEXT PRIMARY KEY REFERENCES units(id) ON DELETE CASCADE,
            active_state  TEXT NOT NULL,
            sub_state     TEXT NOT NULL DEFAULT '',
            healthy       INTEGER,
            observed_at   TEXT,
            last_error    TEXT
        );

        CREATE TABLE IF NOT EXISTS unit_instances (
            unit_id       TEXT NOT NULL REFERENCES units(id) ON DELETE CASCADE,
            replica       INTEGER NOT NULL DEFAULT 0,
            node_id       TEXT,
            active_state  TEXT NOT NULL,
            sub_state     TEXT NOT NULL DEFAULT '',
            healthy       INTEGER,
            invocation_id TEXT,
            pid           INTEGER,
            observed_at   TEXT,
            PRIMARY KEY (unit_id, replica)
        );
        CREATE TABLE IF NOT EXISTS cocktail_db_identity (
            id INTEGER PRIMARY KEY CHECK (id = 1),
            cluster_id TEXT NOT NULL
        );
        CREATE TABLE IF NOT EXISTS control_state (
            id INTEGER PRIMARY KEY CHECK (id = 1),
            schedules TEXT NOT NULL
        );
        "#;
    if conn.kind() == DatabaseKind::Sqlite {
        migrate_sqlite_schema(conn, schema)?;
    } else {
        migrate_server_schema(conn, schema)?;
    }
    for (name, decl) in [
        ("qq_app_id", "TEXT"),
        ("qq_app_secret", "TEXT"),
        ("qq_group_openid", "TEXT"),
        ("qq_user_openid", "TEXT"),
        ("qq_sandbox", "INTEGER NOT NULL DEFAULT 0"),
        ("qq_alerts", "INTEGER NOT NULL DEFAULT 1"),
        ("qq_status_secs", "INTEGER NOT NULL DEFAULT 0"),
        ("net_alert_rx_bps", "REAL NOT NULL DEFAULT 0"),
    ] {
        ensure_column(conn, "panel_settings", name, decl)?;
    }
    ensure_column(conn, "panel_settings", "webhook_url", "TEXT")?;
    for (name, decl) in [("expires_at", "TEXT"), ("csrf_token", "TEXT")] {
        ensure_column(conn, "sessions", name, decl)?;
    }
    for (name, decl) in [
        ("totp_secret", "TEXT"),
        ("totp_enabled", "INTEGER NOT NULL DEFAULT 0"),
    ] {
        ensure_column(conn, "admins", name, decl)?;
    }
    for (name, decl) in [
        ("driver", "TEXT NOT NULL DEFAULT 'minecraft'"),
        ("labels", "TEXT NOT NULL DEFAULT '{}'"),
    ] {
        ensure_column(conn, "units", name, decl)?;
    }
    for (name, decl) in [
        ("token_hash", "TEXT"),
        ("hostname", "TEXT"),
        ("os", "TEXT"),
        ("arch", "TEXT"),
        ("last_seen", "TEXT"),
        ("protocol_version", "INTEGER NOT NULL DEFAULT 1"),
        ("last_seq", "INTEGER NOT NULL DEFAULT 0"),
    ] {
        ensure_column(conn, "nodes", name, decl)?;
    }
    // Older rows never recorded intent; keep their historical behavior.
    ensure_column(
        conn,
        "netops_rules",
        "firewall",
        "INTEGER NOT NULL DEFAULT 1",
    )?;
    ensure_column(conn, "jobs", "client_key", "TEXT")?;
    let mut stmt = conn.prepare(
        "SELECT id, action, unit_id, generation, idempotency_key FROM jobs
         WHERE client_key IS NULL AND unit_id IS NOT NULL AND idempotency_key LIKE '%:client:%'",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, i64>(3)?,
            row.get::<_, String>(4)?,
        ))
    })?;
    let mut backfill = Vec::new();
    for row in rows {
        let (id, action, unit, generation, key) = row?;
        let prefix = format!("{action}:{unit}:{generation}:client:");
        if let Some(client) = key.strip_prefix(&prefix) {
            if !client.is_empty() {
                backfill.push((id, client.to_string()));
            }
        }
    }
    drop(stmt);
    for (id, client) in backfill {
        conn.execute(
            "UPDATE jobs SET client_key = ?1 WHERE id = ?2",
            params![client, id],
        )?;
    }
    ensure_index(
        conn,
        "idx_jobs_client",
        "jobs",
        "unit_id, action, client_key",
    )?;
    let _ = conn.execute("DELETE FROM sessions WHERE expires_at IS NULL", []);
    Ok(())
}

fn ensure_column(conn: &Connection, table: &str, name: &str, decl: &str) -> rusqlite::Result<()> {
    if conn.kind() != DatabaseKind::Sqlite {
        let scope = if conn.kind() == DatabaseKind::Postgresql {
            "current_schema()"
        } else {
            "DATABASE()"
        };
        let count: i64 = conn.query_row(&format!("SELECT COUNT(*) FROM information_schema.columns WHERE table_schema={scope} AND table_name=?1 AND column_name=?2"), params![table, name], |r| r.get(0))?;
        if count == 0 {
            let declaration = server_column(conn.kind(), table, name, decl);
            conn.execute(
                &format!("ALTER TABLE {table} ADD COLUMN {name} {declaration}"),
                [],
            )?;
        }
        return Ok(());
    }
    let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
    let exists = stmt
        .query_map([], |r| r.get::<_, String>(1))?
        .filter_map(Result::ok)
        .any(|col| col == name);
    drop(stmt);
    if !exists {
        conn.execute(&format!("ALTER TABLE {table} ADD COLUMN {name} {decl}"), [])?;
    }
    Ok(())
}

fn server_column(kind: DatabaseKind, table: &str, name: &str, declaration: &str) -> String {
    let mut decl = declaration.replace(
        "INTEGER PRIMARY KEY AUTOINCREMENT",
        if kind == DatabaseKind::Postgresql {
            "BIGSERIAL PRIMARY KEY"
        } else {
            "BIGINT PRIMARY KEY AUTO_INCREMENT"
        },
    );
    decl = decl
        .replace("INTEGER", "BIGINT")
        .replace("REAL", "DOUBLE PRECISION");
    if kind == DatabaseKind::Postgresql {
        return decl.replace(" COLLATE NOCASE", "");
    }
    // MySQL requires bounded types for indexed text. Large JSON, command,
    // error and user-content fields remain LONGTEXT.
    let bounded = matches!(
        name,
        "id" | "unit_id"
            | "job_id"
            | "depends_on"
            | "kind"
            | "desired"
            | "state"
            | "created_at"
            | "at"
            | "node_id"
            | "username"
            | "target"
            | "player"
            | "instance_id"
            | "token"
            | "idempotency_key"
            | "action"
            | "key"
    ) || (table == "player_profiles" && name == "name");
    if bounded {
        decl = decl.replace("TEXT", "VARCHAR(191)");
    } else {
        decl = decl.replace("TEXT", "LONGTEXT");
    }
    if decl.contains("COLLATE NOCASE") {
        decl = decl.replace(" COLLATE NOCASE", "");
        let boundary = decl.find(' ').unwrap_or(decl.len());
        decl.insert_str(boundary, " COLLATE utf8mb4_0900_as_ci");
    }
    if decl.starts_with("LONGTEXT") {
        let defaults = regex::Regex::new(r"DEFAULT ('[^']*')").unwrap();
        decl = defaults.replace_all(&decl, "DEFAULT ($1)").into_owned();
    }
    decl
}

fn ensure_index(
    conn: &Connection,
    index: &str,
    table: &str,
    columns: &str,
) -> rusqlite::Result<()> {
    if conn.kind() == DatabaseKind::Mysql {
        let count: i64 = conn.query_row("SELECT COUNT(*) FROM information_schema.statistics WHERE table_schema=DATABASE() AND table_name=?1 AND index_name=?2", params![table,index], |r| r.get(0))?;
        if count == 0 {
            let columns = columns.replace("client_key", "client_key(255)");
            conn.execute(&format!("CREATE INDEX {index} ON {table}({columns})"), [])?;
        }
    } else {
        conn.execute(
            &format!("CREATE INDEX IF NOT EXISTS {index} ON {table}({columns})"),
            [],
        )?;
    }
    Ok(())
}

fn migrate_server_schema(conn: &Connection, schema: &str) -> rusqlite::Result<()> {
    let index_pattern =
        regex::Regex::new(r"^CREATE INDEX IF NOT EXISTS (\w+) ON (\w+)\((.+)\)$").unwrap();
    let table_pattern = regex::Regex::new(r"^CREATE TABLE IF NOT EXISTS (\w+)").unwrap();
    for statement in schema.split(';') {
        let statement = statement
            .lines()
            .filter(|line| !line.trim_start().starts_with("--"))
            .collect::<Vec<_>>()
            .join("\n");
        let statement = statement.trim();
        if statement.is_empty() {
            continue;
        }
        if let Some(index) = index_pattern.captures(statement) {
            ensure_index(conn, &index[1], &index[2], &index[3])?;
        } else if let Some(table) = table_pattern.captures(statement) {
            let table_name = &table[1];
            let mut lines = Vec::new();
            let mut foreign_keys = Vec::new();
            for line in statement.lines() {
                let line = line.trim();
                let mut parts = line.splitn(2, char::is_whitespace);
                let name = parts.next().unwrap_or_default();
                let declaration = parts.next().unwrap_or_default().trim();
                if declaration.starts_with("TEXT")
                    || declaration.starts_with("INTEGER")
                    || declaration.starts_with("REAL")
                {
                    let mut declaration = server_column(conn.kind(), table_name, name, declaration);
                    if conn.kind() == DatabaseKind::Mysql {
                        if let Some((field, reference)) = declaration.split_once(" REFERENCES ") {
                            foreign_keys.push(format!(
                                "FOREIGN KEY ({name}) REFERENCES {}",
                                reference.trim_end_matches(',')
                            ));
                            declaration = format!(
                                "{field}{}",
                                if reference.ends_with(',') { "," } else { "" }
                            );
                        }
                    }
                    let name = match (conn.kind(), name) {
                        (DatabaseKind::Mysql, "key") => "`key`",
                        (DatabaseKind::Mysql, "condition") => "`condition`",
                        _ => name,
                    };
                    lines.push(format!("{name} {declaration}"));
                } else if line == ")" && conn.kind() == DatabaseKind::Mysql {
                    if !foreign_keys.is_empty() {
                        if let Some(last) = lines.last_mut() {
                            if !last.ends_with(',') {
                                last.push(',');
                            }
                        }
                        lines.push(foreign_keys.join(",\n"));
                    }
                    lines.push(
                        ") ENGINE=InnoDB DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_bin".to_string(),
                    );
                } else {
                    lines.push(line.to_string());
                }
            }
            conn.execute(&lines.join("\n"), [])?;
        } else {
            conn.execute(statement, [])?;
        }
    }
    if conn.kind() == DatabaseKind::Postgresql {
        conn.execute(
            "CREATE UNIQUE INDEX IF NOT EXISTS idx_admins_username_ci ON admins(lower(username))",
            [],
        )?;
        conn.execute("CREATE UNIQUE INDEX IF NOT EXISTS idx_profiles_name_ci ON player_profiles(instance_id, lower(name))", [])?;
    }
    Ok(())
}

#[derive(Clone, Debug)]
pub struct NodeRow {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub token_hash: Option<String>,
    pub hostname: Option<String>,
    pub os: Option<String>,
    pub arch: Option<String>,
    pub last_seen: Option<String>,
    pub created_at: String,
    pub protocol_version: i64,
    pub last_seq: i64,
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct NodeView {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub hostname: Option<String>,
    pub os: Option<String>,
    pub arch: Option<String>,
    pub last_seen: Option<String>,
    pub created_at: String,
    pub online: bool,
    pub cpu_pct: f32,
    pub memory_mib: f32,
    pub rx_bps: f32,
    pub tx_bps: f32,
    pub instance_count: usize,
    pub protocol_version: i64,
    pub last_seq: i64,
    pub nics: Vec<crate::proto::NicStat>,
    pub tcp_estab: u32,
    pub tcp_syn_recv: u32,
    pub tcp_time_wait: u32,
}

impl NodeRow {
    pub fn into_view(self, online: bool) -> NodeView {
        NodeView {
            id: self.id,
            name: self.name,
            kind: self.kind,
            hostname: self.hostname,
            os: self.os,
            arch: self.arch,
            last_seen: self.last_seen,
            created_at: self.created_at,
            online,
            cpu_pct: 0.0,
            memory_mib: 0.0,
            rx_bps: 0.0,
            tx_bps: 0.0,
            instance_count: 0,
            protocol_version: self.protocol_version,
            last_seq: self.last_seq,
            nics: Vec::new(),
            tcp_estab: 0,
            tcp_syn_recv: 0,
            tcp_time_wait: 0,
        }
    }
}

fn map_node(r: &Row<'_>) -> rusqlite::Result<NodeRow> {
    Ok(NodeRow {
        id: r.get(0)?,
        name: r.get(1)?,
        kind: r.get(2)?,
        token_hash: r.get(3)?,
        hostname: r.get(4)?,
        os: r.get(5)?,
        arch: r.get(6)?,
        last_seen: r.get(7)?,
        created_at: r.get(8)?,
        protocol_version: r.get(9)?,
        last_seq: r.get(10)?,
    })
}

pub fn ensure_local_node(conn: &Connection) -> anyhow::Result<()> {
    conn.execute(
        "INSERT OR IGNORE INTO nodes (id, name, kind, token_hash, hostname, os, arch, last_seen, created_at)
         VALUES ('local', '本机控制面', 'local', NULL, NULL, NULL, NULL, NULL, ?1)",
        params![chrono::Utc::now().format("%Y-%m-%d %H:%M:%S").to_string()],
    )?;
    Ok(())
}

pub fn list_nodes(conn: &Connection) -> anyhow::Result<Vec<NodeRow>> {
    let mut stmt = conn.prepare(
        "SELECT id, name, kind, token_hash, hostname, os, arch, last_seen, created_at, protocol_version, last_seq FROM nodes ORDER BY created_at",
    )?;
    let rows = stmt.query_map([], map_node)?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

pub fn get_node(conn: &Connection, id: &str) -> anyhow::Result<Option<NodeRow>> {
    conn.query_row(
        "SELECT id, name, kind, token_hash, hostname, os, arch, last_seen, created_at, protocol_version, last_seq FROM nodes WHERE id = ?1",
        params![id],
        map_node,
    )
    .optional()
    .map_err(Into::into)
}

pub fn insert_agent_node(
    conn: &Connection,
    id: &str,
    name: &str,
    token_hash: &str,
) -> anyhow::Result<()> {
    conn.execute(
        "INSERT INTO nodes (id, name, kind, token_hash, created_at) VALUES (?1, ?2, 'agent', ?3, ?4)",
        params![id, name, token_hash, chrono::Utc::now().format("%Y-%m-%d %H:%M:%S").to_string()],
    )?;
    Ok(())
}

pub fn delete_node(conn: &Connection, id: &str) -> anyhow::Result<()> {
    let n = conn.execute(
        "DELETE FROM nodes WHERE id = ?1 AND kind = 'agent'",
        params![id],
    )?;
    if n == 0 {
        anyhow::bail!("节点不存在");
    }
    Ok(())
}

pub fn touch_node(
    conn: &Connection,
    id: &str,
    hostname: Option<&str>,
    os: Option<&str>,
    arch: Option<&str>,
) -> anyhow::Result<()> {
    if hostname.is_some() || os.is_some() || arch.is_some() {
        conn.execute(
            "UPDATE nodes SET last_seen = ?5,
                hostname = COALESCE(?2, hostname),
                os = COALESCE(?3, os),
                arch = COALESCE(?4, arch)
             WHERE id = ?1",
            params![
                id,
                hostname,
                os,
                arch,
                chrono::Utc::now().format("%Y-%m-%d %H:%M:%S").to_string()
            ],
        )?;
    } else {
        conn.execute(
            "UPDATE nodes SET last_seen = ?2 WHERE id = ?1",
            params![
                id,
                chrono::Utc::now().format("%Y-%m-%d %H:%M:%S").to_string()
            ],
        )?;
    }
    Ok(())
}

pub(crate) fn replace_instances_in(
    tx: &Transaction<'_>,
    instances: &[crate::instance::Instance],
) -> anyhow::Result<()> {
    tx.execute("DELETE FROM instances", [])?;
    {
        let mut stmt =
            tx.prepare("INSERT INTO instances (id, node_id, payload) VALUES (?1, ?2, ?3)")?;
        for inst in instances {
            let payload = serde_json::to_string(inst)?;
            let node_id = if inst.spec.node_id.is_empty() {
                "local"
            } else {
                inst.spec.node_id.as_str()
            };
            stmt.execute(params![inst.id, node_id, payload])?;
        }
    }
    Ok(())
}

pub fn load_instances(conn: &Connection) -> anyhow::Result<Vec<crate::instance::Instance>> {
    let mut stmt = conn.prepare("SELECT payload FROM instances")?;
    let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
    let mut out = Vec::new();
    for row in rows {
        let raw = row?;
        let mut inst: crate::instance::Instance = serde_json::from_str(&raw)?;
        inst.process = None;
        inst.last_metrics = None;
        inst.last_players.clear();
        if inst.spec.node_id.is_empty() {
            inst.spec.node_id = "local".into();
        }
        out.push(inst);
    }
    Ok(out)
}

pub fn load_schedules(conn: &Connection) -> anyhow::Result<Option<Vec<crate::instance::Schedule>>> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT schedules FROM control_state WHERE id = 1",
            [],
            |r| r.get(0),
        )
        .optional()?;
    raw.map(|raw| serde_json::from_str(&raw).map_err(Into::into))
        .transpose()
}

pub fn store_schedules(
    conn: &Connection,
    schedules: &[crate::instance::Schedule],
) -> anyhow::Result<()> {
    conn.execute("INSERT INTO control_state (id, schedules) VALUES (1, ?1) ON CONFLICT(id) DO UPDATE SET schedules = excluded.schedules", params![serde_json::to_string(schedules)?])?;
    Ok(())
}

#[derive(Clone, Debug)]
pub struct PanelRow {
    pub panel_name: String,
    pub webhook_url: Option<String>,
    pub qq_app_id: String,
    pub qq_app_secret: String,
    pub qq_group_openid: String,
    pub qq_user_openid: String,
    pub qq_sandbox: bool,
    pub qq_alerts: bool,
    pub qq_status_secs: u64,
    pub net_alert_rx_bps: f32,
}

#[derive(Clone, Debug)]
pub struct AdminRow {
    pub id: i64,
    pub username: String,
    pub password_hash: String,
    pub role: String,
    pub created_at: String,
}

pub fn panel(conn: &Connection) -> anyhow::Result<PanelRow> {
    conn.query_row(
        "SELECT panel_name, webhook_url, qq_app_id, qq_app_secret, qq_group_openid,
                qq_user_openid, qq_sandbox, qq_alerts, qq_status_secs, net_alert_rx_bps
         FROM panel_settings WHERE id = 1",
        [],
        |r| {
            Ok(PanelRow {
                panel_name: r.get(0)?,
                webhook_url: r.get(1)?,
                qq_app_id: r.get::<_, Option<String>>(2)?.unwrap_or_default(),
                qq_app_secret: r.get::<_, Option<String>>(3)?.unwrap_or_default(),
                qq_group_openid: r.get::<_, Option<String>>(4)?.unwrap_or_default(),
                qq_user_openid: r.get::<_, Option<String>>(5)?.unwrap_or_default(),
                qq_sandbox: r.get::<_, Option<i64>>(6)?.unwrap_or(0) != 0,
                qq_alerts: r.get::<_, Option<i64>>(7)?.unwrap_or(1) != 0,
                qq_status_secs: r.get::<_, Option<i64>>(8)?.unwrap_or(0).max(0) as u64,
                net_alert_rx_bps: r.get::<_, Option<f64>>(9)?.unwrap_or(0.0) as f32,
            })
        },
    )
    .map_err(Into::into)
}

pub fn update_panel(
    conn: &Connection,
    panel_name: Option<&str>,
    webhook_url: Option<Option<&str>>,
) -> anyhow::Result<PanelRow> {
    let mut current = panel(conn)?;
    if let Some(name) = panel_name {
        let trimmed = name.trim();
        if !trimmed.is_empty() {
            current.panel_name = trimmed.to_string();
        }
    }
    if let Some(url) = webhook_url {
        current.webhook_url = url
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
    }
    write_panel(conn, &current)?;
    Ok(current)
}

fn write_panel(conn: &Connection, row: &PanelRow) -> anyhow::Result<()> {
    conn.execute(
        "UPDATE panel_settings SET
            panel_name = ?1, webhook_url = ?2,
            qq_app_id = ?3, qq_app_secret = ?4, qq_group_openid = ?5, qq_user_openid = ?6,
            qq_sandbox = ?7, qq_alerts = ?8, qq_status_secs = ?9, net_alert_rx_bps = ?10
         WHERE id = 1",
        params![
            row.panel_name,
            row.webhook_url,
            null_if_empty(&row.qq_app_id),
            null_if_empty(&row.qq_app_secret),
            null_if_empty(&row.qq_group_openid),
            null_if_empty(&row.qq_user_openid),
            row.qq_sandbox as i64,
            row.qq_alerts as i64,
            row.qq_status_secs as i64,
            row.net_alert_rx_bps as f64,
        ],
    )?;
    Ok(())
}

fn null_if_empty(s: &str) -> Option<&str> {
    let t = s.trim();
    if t.is_empty() { None } else { Some(t) }
}

#[derive(Default)]
pub struct PanelPatch {
    pub panel_name: Option<String>,
    pub webhook_url: Option<Option<String>>,
    pub qq_app_id: Option<String>,
    pub qq_app_secret: Option<String>,
    pub qq_group_openid: Option<String>,
    pub qq_user_openid: Option<String>,
    pub qq_sandbox: Option<bool>,
    pub qq_alerts: Option<bool>,
    pub qq_status_secs: Option<u64>,
    pub net_alert_rx_bps: Option<f32>,
}

pub fn patch_panel(conn: &Connection, patch: PanelPatch) -> anyhow::Result<PanelRow> {
    let mut current = panel(conn)?;
    if let Some(name) = patch.panel_name.as_deref() {
        let trimmed = name.trim();
        if !trimmed.is_empty() {
            current.panel_name = trimmed.to_string();
        }
    }
    if let Some(url) = patch.webhook_url {
        current.webhook_url = url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
    }
    if let Some(v) = patch.qq_app_id {
        current.qq_app_id = v.trim().to_string();
    }
    if let Some(v) = patch.qq_app_secret {
        let t = v.trim();
        if !t.is_empty() && t != "********" {
            current.qq_app_secret = t.to_string();
        }
    }
    if let Some(v) = patch.qq_group_openid {
        current.qq_group_openid = v.trim().to_string();
    }
    if let Some(v) = patch.qq_user_openid {
        current.qq_user_openid = v.trim().to_string();
    }
    if let Some(v) = patch.qq_sandbox {
        current.qq_sandbox = v;
    }
    if let Some(v) = patch.qq_alerts {
        current.qq_alerts = v;
    }
    if let Some(v) = patch.qq_status_secs {
        current.qq_status_secs = if v == 0 { 0 } else { v.max(60) };
    }
    if let Some(v) = patch.net_alert_rx_bps {
        current.net_alert_rx_bps = v.max(0.0);
    }
    write_panel(conn, &current)?;
    Ok(current)
}

pub fn superadmin(conn: &Connection) -> anyhow::Result<Option<AdminRow>> {
    conn.query_row(
        "SELECT id, username, password_hash, role, created_at FROM admins
         ORDER BY CASE WHEN role = 'superadmin' THEN 0 ELSE 1 END, id ASC LIMIT 1",
        [],
        |r| {
            Ok(AdminRow {
                id: r.get(0)?,
                username: r.get(1)?,
                password_hash: r.get(2)?,
                role: r.get(3)?,
                created_at: r.get(4)?,
            })
        },
    )
    .optional()
    .map_err(Into::into)
}

pub fn insert_superadmin(
    conn: &Connection,
    username: &str,
    password_hash: &str,
    created_at: &str,
) -> anyhow::Result<AdminRow> {
    let inserted = conn.execute(
        "INSERT INTO admins (username, password_hash, role, created_at)
         SELECT ?1, ?2, 'superadmin', ?3 WHERE NOT EXISTS (SELECT 1 FROM admins)",
        params![username, password_hash, created_at],
    )?;
    anyhow::ensure!(inserted == 1, "highest administrator already initialized");
    admin_by_username(conn, username)?
        .ok_or_else(|| anyhow::anyhow!("inserted administrator missing"))
}

/// Hold the same write transaction across credential changes and session revocation.
pub fn replace_password(
    tx: &crate::db_backend::Transaction<'_>,
    admin: &AdminRow,
    hash: &str,
) -> anyhow::Result<AdminRow> {
    let current = admin_by_id(tx, admin.id)?.ok_or_else(|| anyhow::anyhow!("用户不存在"))?;
    anyhow::ensure!(
        current.password_hash == admin.password_hash && current.role == admin.role,
        "账号已变更，请重新登录"
    );
    tx.execute(
        "UPDATE admins SET password_hash = ?1 WHERE id = ?2",
        params![hash, admin.id],
    )?;
    delete_sessions_for_admin(tx, admin.id)?;
    Ok(AdminRow {
        password_hash: hash.into(),
        ..current
    })
}

pub fn rename_admin(conn: &Connection, id: i64, username: &str) -> anyhow::Result<AdminRow> {
    conn.execute(
        "UPDATE admins SET username = ?1 WHERE id = ?2",
        params![username, id],
    )?;
    conn.query_row(
        "SELECT id, username, password_hash, role, created_at FROM admins WHERE id = ?1",
        params![id],
        map_admin,
    )
    .map_err(Into::into)
}

pub fn update_admin_role(conn: &Connection, id: i64, role: &str) -> anyhow::Result<AdminRow> {
    let target = admin_by_id(conn, id)?.ok_or_else(|| anyhow::anyhow!("用户不存在"))?;
    if target.role == "superadmin" && role != "superadmin" {
        let owners: i64 = conn.query_row(
            "SELECT COUNT(*) FROM admins WHERE role = 'superadmin'",
            [],
            |r| r.get(0),
        )?;
        if owners <= 1 {
            anyhow::bail!("至少保留一名 Owner");
        }
    }
    conn.execute(
        "UPDATE admins SET role = ?1 WHERE id = ?2",
        params![role, id],
    )?;
    admin_by_id(conn, id)?.ok_or_else(|| anyhow::anyhow!("用户不存在"))
}

pub fn insert_session(
    conn: &Connection,
    token: &str,
    admin_id: i64,
    created_at: &str,
    expires_at: &str,
    csrf_token: &str,
) -> anyhow::Result<()> {
    conn.execute(
        "INSERT INTO sessions (token, admin_id, created_at, expires_at, csrf_token)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![token, admin_id, created_at, expires_at, csrf_token],
    )?;
    Ok(())
}

#[derive(Clone, Debug)]
pub struct SessionRow {
    pub admin: AdminRow,
    pub csrf_token: String,
}

pub fn session_lookup(conn: &Connection, token: &str) -> anyhow::Result<Option<SessionRow>> {
    let now = chrono::Utc::now().to_rfc3339();
    conn.query_row(
        "SELECT a.id, a.username, a.password_hash, a.role, a.created_at,
                COALESCE(s.csrf_token, '')
         FROM sessions s JOIN admins a ON a.id = s.admin_id
         WHERE s.token = ?1 AND s.expires_at IS NOT NULL AND s.expires_at > ?2",
        params![token, now],
        |r| {
            Ok(SessionRow {
                admin: AdminRow {
                    id: r.get(0)?,
                    username: r.get(1)?,
                    password_hash: r.get(2)?,
                    role: r.get(3)?,
                    created_at: r.get(4)?,
                },
                csrf_token: r.get(5)?,
            })
        },
    )
    .optional()
    .map_err(Into::into)
}

pub fn delete_session(conn: &Connection, token: &str) -> anyhow::Result<()> {
    conn.execute("DELETE FROM sessions WHERE token = ?1", params![token])?;
    Ok(())
}

pub fn delete_sessions_for_admin(conn: &Connection, admin_id: i64) -> anyhow::Result<usize> {
    let n = conn.execute(
        "DELETE FROM sessions WHERE admin_id = ?1",
        params![admin_id],
    )?;
    Ok(n)
}

pub fn revoke_other_sessions(
    tx: &crate::db_backend::Transaction<'_>,
    admin_id: i64,
    current_token: &str,
) -> anyhow::Result<()> {
    tx.execute(
        "DELETE FROM sessions WHERE admin_id = ?1 AND token <> ?2",
        params![admin_id, current_token],
    )?;
    Ok(())
}

pub fn purge_expired_sessions(conn: &Connection) -> anyhow::Result<usize> {
    let now = chrono::Utc::now().to_rfc3339();
    let n = conn.execute(
        "DELETE FROM sessions WHERE expires_at IS NOT NULL AND expires_at <= ?1",
        params![now],
    )?;
    Ok(n)
}

pub fn admin_by_username(conn: &Connection, username: &str) -> anyhow::Result<Option<AdminRow>> {
    conn.query_row(
        "SELECT id, username, password_hash, role, created_at FROM admins
         WHERE LOWER(username) = LOWER(?1)",
        params![username.trim()],
        map_admin,
    )
    .optional()
    .map_err(Into::into)
}

pub fn admin_by_id(conn: &Connection, id: i64) -> anyhow::Result<Option<AdminRow>> {
    conn.query_row(
        "SELECT id, username, password_hash, role, created_at FROM admins WHERE id = ?1",
        params![id],
        map_admin,
    )
    .optional()
    .map_err(Into::into)
}

fn map_admin(r: &Row<'_>) -> rusqlite::Result<AdminRow> {
    Ok(AdminRow {
        id: r.get(0)?,
        username: r.get(1)?,
        password_hash: r.get(2)?,
        role: r.get(3)?,
        created_at: r.get(4)?,
    })
}

pub fn login_attempts(conn: &Connection, username: &str) -> anyhow::Result<(u32, Option<String>)> {
    conn.query_row(
        "SELECT fails, locked_until FROM login_attempts WHERE LOWER(username) = LOWER(?1)",
        params![username.trim()],
        |r| Ok((r.get::<_, i64>(0)? as u32, r.get::<_, Option<String>>(1)?)),
    )
    .optional()
    .map(|v| v.unwrap_or((0, None)))
    .map_err(Into::into)
}

pub fn record_login_failure(
    conn: &Connection,
    username: &str,
    window_secs: i64,
    lock_secs: i64,
) -> anyhow::Result<u32> {
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let name = username.trim().to_ascii_lowercase();
    let now = chrono::Utc::now();
    let now_s = now.to_rfc3339();
    let (fails, first_at, locked_until) = tx
        .query_row(
            "SELECT fails, first_at, locked_until FROM login_attempts WHERE LOWER(username) = LOWER(?1)",
            params![name],
            |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<String>>(2)?,
                ))
            },
        )
        .optional()?
        .unwrap_or((0, now_s.clone(), None));
    let stale = chrono::DateTime::parse_from_rfc3339(&first_at)
        .map(|t| (now - t.with_timezone(&chrono::Utc)).num_seconds() >= window_secs)
        .unwrap_or(true);
    let base = if stale { 0 } else { fails };
    let first = if stale { now_s.clone() } else { first_at };
    let next = base + 1;
    let lock = if next >= crate::auth::LOGIN_MAX_FAILS as i64 {
        Some((now + chrono::Duration::seconds(lock_secs)).to_rfc3339())
    } else {
        locked_until
    };
    tx.execute(
        "INSERT INTO login_attempts (username, fails, first_at, locked_until)
         VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(username) DO UPDATE SET
            fails = excluded.fails,
            first_at = excluded.first_at,
            locked_until = excluded.locked_until",
        params![name, next, first, lock],
    )?;
    tx.commit()?;
    Ok(next as u32)
}

pub fn clear_login_failures(conn: &Connection, username: &str) -> anyhow::Result<()> {
    conn.execute(
        "DELETE FROM login_attempts WHERE LOWER(username) = LOWER(?1)",
        params![username.trim()],
    )?;
    Ok(())
}

pub fn login_locked(conn: &Connection, username: &str) -> anyhow::Result<bool> {
    let (_, locked_until) = login_attempts(conn, username)?;
    let Some(until) = locked_until else {
        return Ok(false);
    };
    Ok(chrono::DateTime::parse_from_rfc3339(&until)
        .map(|t| t.with_timezone(&chrono::Utc) > chrono::Utc::now())
        .unwrap_or(false))
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct NetopsRule {
    pub id: String,
    pub cidr: String,
    pub verdict: String,
    pub proto: String,
    pub port: Option<u16>,
    pub instance_id: Option<String>,
    pub ttl_secs: u64,
    pub expires_at: Option<String>,
    pub comment: Option<String>,
    pub firewall: bool,
    pub game_ban: bool,
    pub created_at: String,
    pub applied: bool,
    pub apply_error: Option<String>,
}

pub fn list_netops(conn: &Connection) -> anyhow::Result<Vec<NetopsRule>> {
    let mut stmt = conn.prepare(
        "SELECT id, cidr, verdict, proto, port, instance_id, ttl_secs, expires_at,
                comment, game_ban, created_at, applied, apply_error, firewall
         FROM netops_rules ORDER BY created_at DESC",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok(NetopsRule {
            id: r.get(0)?,
            cidr: r.get(1)?,
            verdict: r.get(2)?,
            proto: r.get(3)?,
            port: r.get::<_, Option<i64>>(4)?.map(|p| p as u16),
            instance_id: r.get(5)?,
            ttl_secs: r.get::<_, i64>(6)? as u64,
            expires_at: r.get(7)?,
            comment: r.get(8)?,
            game_ban: r.get::<_, i64>(9)? != 0,
            created_at: r.get(10)?,
            applied: r.get::<_, i64>(11)? != 0,
            apply_error: r.get(12)?,
            firewall: r.get::<_, i64>(13)? != 0,
        })
    })?;
    Ok(rows.filter_map(Result::ok).collect())
}

pub fn insert_netops(conn: &Connection, rule: &NetopsRule) -> anyhow::Result<()> {
    conn.execute(
        "INSERT INTO netops_rules (
            id, cidr, verdict, proto, port, instance_id, ttl_secs, expires_at,
            comment, game_ban, created_at, applied, apply_error, firewall
        ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14)",
        params![
            rule.id,
            rule.cidr,
            rule.verdict,
            rule.proto,
            rule.port.map(|p| p as i64),
            rule.instance_id,
            rule.ttl_secs as i64,
            rule.expires_at,
            rule.comment,
            rule.game_ban as i64,
            rule.created_at,
            rule.applied as i64,
            rule.apply_error,
            rule.firewall as i64,
        ],
    )?;
    Ok(())
}

pub fn delete_netops(conn: &Connection, id: &str) -> anyhow::Result<Option<NetopsRule>> {
    let found = list_netops(conn)?.into_iter().find(|r| r.id == id);
    conn.execute("DELETE FROM netops_rules WHERE id = ?1", params![id])?;
    Ok(found)
}

pub fn expire_netops(conn: &Connection, now: &str) -> anyhow::Result<usize> {
    let n = conn.execute(
        "DELETE FROM netops_rules WHERE expires_at IS NOT NULL AND expires_at <= ?1",
        params![now],
    )?;
    Ok(n)
}

pub fn mark_netops_applied(
    conn: &Connection,
    applied: bool,
    error: Option<&str>,
) -> anyhow::Result<()> {
    conn.execute(
        "UPDATE netops_rules SET applied = ?1, apply_error = ?2 WHERE firewall <> 0",
        params![applied as i64, error],
    )?;
    Ok(())
}

#[derive(Clone, Debug)]
pub struct PlayerRow {
    pub name: String,
    pub uuid: Option<String>,
    pub first_seen: String,
    pub last_seen: String,
    pub total_secs: u64,
    pub last_world: Option<String>,
    pub last_ping_ms: Option<f32>,
    pub last_ip: Option<String>,
}

pub fn upsert_player(
    conn: &Connection,
    instance_id: &str,
    name: &str,
    uuid: Option<&str>,
    ip: Option<&str>,
    world: Option<&str>,
    ping: Option<f32>,
    now: &str,
    left: bool,
    add_secs: u64,
) -> anyhow::Result<()> {
    conn.execute(
        "INSERT INTO player_profiles (
            instance_id, name, uuid, first_seen, last_seen, last_left, total_secs,
            last_world, last_ping_ms, last_ip
         ) VALUES (?1,?2,?3,?4,?4,?5,?10,?6,?7,?8)
         ON CONFLICT(instance_id, name) DO UPDATE SET
            uuid = COALESCE(excluded.uuid, player_profiles.uuid),
            last_ip = COALESCE(excluded.last_ip, player_profiles.last_ip),
            last_world = COALESCE(excluded.last_world, player_profiles.last_world),
            last_ping_ms = COALESCE(excluded.last_ping_ms, player_profiles.last_ping_ms),
            last_seen = excluded.last_seen,
            last_left = CASE WHEN ?9 <> 0 THEN excluded.last_seen ELSE player_profiles.last_left END,
            total_secs = player_profiles.total_secs + ?10",
        params![
            instance_id,
            name,
            uuid,
            now,
            if left { Some(now) } else { None::<&str> },
            world,
            ping,
            ip,
            left as i64,
            add_secs as i64,
        ],
    )?;
    Ok(())
}

pub fn list_players(conn: &Connection, instance_id: &str) -> anyhow::Result<Vec<PlayerRow>> {
    let mut stmt = conn.prepare(
        "SELECT name, uuid, first_seen, last_seen, total_secs, last_world, last_ping_ms, last_ip
         FROM player_profiles WHERE instance_id = ?1 ORDER BY last_seen DESC",
    )?;
    let rows = stmt.query_map(params![instance_id], |r| {
        Ok(PlayerRow {
            name: r.get(0)?,
            uuid: r.get(1)?,
            first_seen: r.get(2)?,
            last_seen: r.get(3)?,
            total_secs: r.get::<_, i64>(4)? as u64,
            last_world: r.get(5)?,
            last_ping_ms: r.get(6)?,
            last_ip: r.get(7)?,
        })
    })?;
    Ok(rows.filter_map(Result::ok).collect())
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct AutomationRow {
    pub id: String,
    pub instance_id: Option<String>,
    pub name: String,
    pub enabled: bool,
    pub condition: String,
    pub threshold: f32,
    pub duration_secs: u64,
    pub actions: Vec<String>,
    pub last_fired: Option<String>,
    pub created_at: String,
}

pub fn list_automations(
    conn: &Connection,
    instance_id: Option<&str>,
) -> anyhow::Result<Vec<AutomationRow>> {
    let mut stmt = conn.prepare(
        "SELECT id, instance_id, name, enabled, condition, threshold, duration_secs, actions, last_fired, created_at
         FROM automations ORDER BY created_at DESC",
    )?;
    let rows = stmt.query_map([], |r| {
        let actions: String = r.get(7)?;
        Ok(AutomationRow {
            id: r.get(0)?,
            instance_id: r.get(1)?,
            name: r.get(2)?,
            enabled: r.get::<_, i64>(3)? != 0,
            condition: r.get(4)?,
            threshold: r.get::<_, f64>(5)? as f32,
            duration_secs: r.get::<_, i64>(6)? as u64,
            actions: serde_json::from_str(&actions).unwrap_or_default(),
            last_fired: r.get(8)?,
            created_at: r.get(9)?,
        })
    })?;
    let all: Vec<_> = rows.filter_map(Result::ok).collect();
    Ok(match instance_id {
        Some(id) => all
            .into_iter()
            .filter(|a| a.instance_id.as_deref() == Some(id) || a.instance_id.is_none())
            .collect(),
        None => all,
    })
}

pub fn insert_automation(conn: &Connection, row: &AutomationRow) -> anyhow::Result<()> {
    let actions = serde_json::to_string(&row.actions)?;
    conn.execute(
        "INSERT INTO automations (id, instance_id, name, enabled, condition, threshold, duration_secs, actions, last_fired, created_at)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
        params![
            row.id,
            row.instance_id,
            row.name,
            row.enabled as i64,
            row.condition,
            row.threshold as f64,
            row.duration_secs as i64,
            actions,
            row.last_fired,
            row.created_at,
        ],
    )?;
    Ok(())
}

pub fn delete_automation(conn: &Connection, id: &str) -> anyhow::Result<()> {
    conn.execute("DELETE FROM automations WHERE id = ?1", params![id])?;
    Ok(())
}

pub fn mark_automation_fired(conn: &Connection, id: &str, at: &str) -> anyhow::Result<()> {
    conn.execute(
        "UPDATE automations SET last_fired = ?1 WHERE id = ?2",
        params![at, id],
    )?;
    Ok(())
}

pub fn list_admins(conn: &Connection) -> anyhow::Result<Vec<AdminRow>> {
    let mut stmt = conn
        .prepare("SELECT id, username, password_hash, role, created_at FROM admins ORDER BY id")?;
    let rows = stmt.query_map([], |r| {
        Ok(AdminRow {
            id: r.get(0)?,
            username: r.get(1)?,
            password_hash: r.get(2)?,
            role: r.get(3)?,
            created_at: r.get(4)?,
        })
    })?;
    Ok(rows.filter_map(Result::ok).collect())
}

pub fn insert_admin(
    conn: &Connection,
    username: &str,
    password_hash: &str,
    role: &str,
    created_at: &str,
) -> anyhow::Result<()> {
    conn.execute(
        "INSERT INTO admins (username, password_hash, role, created_at) VALUES (?1,?2,?3,?4)",
        params![username, password_hash, role, created_at],
    )?;
    Ok(())
}

pub fn delete_admin(conn: &Connection, id: i64) -> anyhow::Result<()> {
    let target = admin_by_id(conn, id)?.ok_or_else(|| anyhow::anyhow!("用户不存在"))?;
    if target.role == "superadmin" {
        let owners: i64 = conn.query_row(
            "SELECT COUNT(*) FROM admins WHERE role = 'superadmin'",
            [],
            |r| r.get(0),
        )?;
        if owners <= 1 {
            anyhow::bail!("至少保留一名 Owner");
        }
    }
    let n = conn.execute("DELETE FROM admins WHERE id = ?1", params![id])?;
    if n == 0 {
        anyhow::bail!("用户不存在");
    }
    Ok(())
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct AuditRow {
    pub at: String,
    pub action: String,
    pub instance_id: Option<String>,
    pub actor: String,
    pub detail: serde_json::Value,
}

pub fn insert_audit(conn: &Connection, row: &AuditRow) -> anyhow::Result<()> {
    conn.execute(
        "INSERT INTO audit_log (at, action, instance_id, actor, detail) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            row.at,
            row.action,
            row.instance_id,
            row.actor,
            serde_json::to_string(&row.detail)?
        ],
    )?;
    Ok(())
}

pub fn query_audit(
    conn: &Connection,
    limit: usize,
    offset: usize,
    action: Option<&str>,
    instance_id: Option<&str>,
    actor: Option<&str>,
    q: Option<&str>,
) -> anyhow::Result<(Vec<AuditRow>, usize)> {
    let mut sql =
        String::from("SELECT at, action, instance_id, actor, detail FROM audit_log WHERE 1=1");
    let mut args: Vec<String> = Vec::new();
    if let Some(a) = action {
        sql.push_str(" AND (action = ? OR LOWER(action) LIKE LOWER(?))");
        args.push(a.to_string());
        args.push(format!("{a}.%"));
    }
    if let Some(i) = instance_id {
        sql.push_str(" AND instance_id = ?");
        args.push(i.to_string());
    }
    if let Some(a) = actor {
        sql.push_str(" AND LOWER(actor) = LOWER(?)");
        args.push(a.to_string());
    }
    if let Some(q) = q {
        sql.push_str(" AND (LOWER(action) LIKE LOWER(?) OR LOWER(actor) LIKE LOWER(?) OR LOWER(detail) LIKE LOWER(?))");
        let like = format!("%{q}%");
        args.push(like.clone());
        args.push(like.clone());
        args.push(like);
    }
    let total: i64 = conn.query_row(
        &format!("SELECT COUNT(*) FROM ({sql}) AS matching_rows"),
        args.iter()
            .map(|v| rusqlite::types::Value::Text(v.clone()))
            .collect::<Vec<_>>(),
        |r| r.get(0),
    )?;
    sql.push_str(" ORDER BY id DESC LIMIT ? OFFSET ?");
    let mut all: Vec<rusqlite::types::Value> =
        args.into_iter().map(rusqlite::types::Value::Text).collect();
    all.push(rusqlite::types::Value::Integer(limit as i64));
    all.push(rusqlite::types::Value::Integer(offset as i64));
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(all, |r| {
        let detail: String = r.get(4)?;
        Ok(AuditRow {
            at: r.get(0)?,
            action: r.get(1)?,
            instance_id: r.get(2)?,
            actor: r.get(3)?,
            detail: serde_json::from_str(&detail).unwrap_or(serde_json::Value::Null),
        })
    })?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok((out, total as usize))
}

pub fn prune_audit(conn: &Connection, keep: usize) -> anyhow::Result<usize> {
    if keep == 0 {
        return Ok(conn.execute("DELETE FROM audit_log", [])?);
    }
    let n = conn.execute(
        "DELETE FROM audit_log WHERE id < (SELECT MIN(id) FROM (SELECT id FROM audit_log ORDER BY id DESC LIMIT ?1) AS retained)",
        params![keep as i64],
    )?;
    Ok(n)
}

pub fn set_admin_totp(conn: &Connection, id: i64, secret: Option<&str>) -> anyhow::Result<()> {
    conn.execute(
        "UPDATE admins SET totp_secret = ?1, totp_enabled = ?2 WHERE id = ?3",
        params![secret, secret.is_some() as i64, id],
    )?;
    Ok(())
}

pub fn set_admin_totp_pending(conn: &Connection, id: i64, secret: &str) -> anyhow::Result<()> {
    conn.execute(
        "UPDATE admins SET totp_secret = ?1, totp_enabled = 0 WHERE id = ?2",
        params![secret, id],
    )?;
    Ok(())
}

pub fn enable_admin_totp(conn: &Connection, id: i64) -> anyhow::Result<()> {
    conn.execute(
        "UPDATE admins SET totp_enabled = 1 WHERE id = ?1 AND totp_secret IS NOT NULL",
        params![id],
    )?;
    Ok(())
}

pub fn admin_2fa_enabled(conn: &Connection, id: i64) -> anyhow::Result<bool> {
    conn.query_row(
        "SELECT totp_enabled FROM admins WHERE id = ?1",
        params![id],
        |r| Ok(r.get::<_, i64>(0)? != 0),
    )
    .optional()
    .map(|v| v.unwrap_or(false))
    .map_err(Into::into)
}

/// Read the 2FA decision and its secret from the same database snapshot.
pub fn admin_totp_state(conn: &Connection, id: i64) -> anyhow::Result<(bool, Option<String>)> {
    conn.query_row(
        "SELECT totp_enabled, totp_secret FROM admins WHERE id = ?1",
        params![id],
        |r| Ok((r.get::<_, i64>(0)? != 0, r.get(1)?)),
    )
    .map_err(Into::into)
}

pub fn set_node_seq(conn: &Connection, id: &str, seq: i64) -> anyhow::Result<()> {
    conn.execute(
        "UPDATE nodes SET last_seq = ?1 WHERE id = ?2",
        params![seq, id],
    )?;
    Ok(())
}

pub fn set_node_protocol(conn: &Connection, id: &str, version: i64) -> anyhow::Result<()> {
    conn.execute(
        "UPDATE nodes SET protocol_version = ?1 WHERE id = ?2",
        params![version, id],
    )?;
    Ok(())
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct BanRow {
    pub id: String,
    pub target: String,
    pub target_kind: String,
    pub reason: String,
    pub banned_by: String,
    pub banned_at: String,
    pub expires_at: Option<String>,
    pub instances: Vec<String>,
    pub active: bool,
    pub source: String,
}

fn split_instances(raw: &str) -> Vec<String> {
    raw.split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

fn map_ban(r: &Row<'_>) -> rusqlite::Result<BanRow> {
    let instances: String = r.get(7)?;
    Ok(BanRow {
        id: r.get(0)?,
        target: r.get(1)?,
        target_kind: r.get(2)?,
        reason: r.get(3)?,
        banned_by: r.get(4)?,
        banned_at: r.get(5)?,
        expires_at: r.get(6)?,
        instances: split_instances(&instances),
        active: r.get::<_, i64>(8)? != 0,
        source: r.get(9)?,
    })
}

const BAN_COLS: &str =
    "id, target, target_kind, reason, banned_by, banned_at, expires_at, instances, active, source";

pub fn list_bans(conn: &Connection, include_inactive: bool) -> anyhow::Result<Vec<BanRow>> {
    list_bans_limited(conn, include_inactive, 2000)
}

pub fn list_bans_limited(
    conn: &Connection,
    include_inactive: bool,
    limit: usize,
) -> anyhow::Result<Vec<BanRow>> {
    let cap = limit.clamp(1, 5000);
    let sql = if include_inactive {
        format!("SELECT {BAN_COLS} FROM global_bans ORDER BY banned_at DESC LIMIT {cap}")
    } else {
        format!(
            "SELECT {BAN_COLS} FROM global_bans WHERE active = 1 ORDER BY banned_at DESC LIMIT {cap}"
        )
    };
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map([], map_ban)?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

pub fn insert_ban(
    conn: &Connection,
    id: &str,
    target: &str,
    kind: &str,
    reason: &str,
    by: &str,
    expires_at: Option<&str>,
    instances: &[String],
    source: &str,
) -> anyhow::Result<()> {
    conn.execute(
        "INSERT INTO global_bans (id, target, target_kind, reason, banned_by, banned_at, expires_at, instances, active, source)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 1, ?9)",
        params![
            id,
            target,
            kind,
            reason,
            by,
            chrono::Utc::now().to_rfc3339(),
            expires_at,
            instances.join(","),
            source
        ],
    )?;
    Ok(())
}

pub fn deactivate_ban(conn: &Connection, id: &str) -> anyhow::Result<bool> {
    let n = conn.execute(
        "UPDATE global_bans SET active = 0 WHERE id = ?1",
        params![id],
    )?;
    Ok(n > 0)
}

pub fn active_bans_for(conn: &Connection, instance: &str) -> anyhow::Result<Vec<BanRow>> {
    let now = chrono::Utc::now();
    let mut out = Vec::new();
    // The backend materializes each query. Page in a deterministic order
    // and apply the public cap only after scope and expiry filtering.
    let mut offset = 0;
    loop {
        let mut stmt = conn.prepare(&format!(
            "SELECT {BAN_COLS} FROM global_bans WHERE active = 1
             ORDER BY banned_at DESC, id DESC LIMIT 500 OFFSET {offset}"
        ))?;
        let mut n = 0;
        for row in stmt.query_map([], map_ban)? {
            let b = row?;
            n += 1;
            if !b.instances.is_empty() && !b.instances.iter().any(|i| i == instance) {
                continue;
            }
            if b.expires_at
                .as_deref()
                .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
                .is_some_and(|t| t <= now)
            {
                continue;
            }
            out.push(b);
            if out.len() == 2000 {
                return Ok(out);
            }
        }
        if n < 500 {
            return Ok(out);
        }
        offset += n;
    }
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct TicketRow {
    pub id: String,
    pub kind: String,
    pub state: String,
    pub player: String,
    pub instance_id: String,
    pub subject: String,
    pub body: String,
    pub created_at: String,
    pub updated_at: String,
    pub handler: Option<String>,
    pub resolution: String,
    pub notes: serde_json::Value,
}

const TICKET_COLS: &str = "id, kind, state, player, instance_id, subject, body, created_at, updated_at, handler, resolution, notes";

fn map_ticket(r: &Row<'_>) -> rusqlite::Result<TicketRow> {
    let notes: String = r.get(11)?;
    Ok(TicketRow {
        id: r.get(0)?,
        kind: r.get(1)?,
        state: r.get(2)?,
        player: r.get(3)?,
        instance_id: r.get(4)?,
        subject: r.get(5)?,
        body: r.get(6)?,
        created_at: r.get(7)?,
        updated_at: r.get(8)?,
        handler: r.get(9)?,
        resolution: r.get(10)?,
        notes: serde_json::from_str(&notes).unwrap_or(serde_json::Value::Array(Vec::new())),
    })
}

pub fn list_tickets_limited(
    conn: &Connection,
    open_only: bool,
    player: Option<&str>,
    limit: usize,
) -> anyhow::Result<Vec<TicketRow>> {
    let cap = limit.clamp(1, 2000);
    let mut sql = format!("SELECT {TICKET_COLS} FROM tickets WHERE 1 = 1");
    if open_only {
        sql.push_str(" AND state IN ('open', 'claimed')");
    }
    if player.is_some() {
        sql.push_str(" AND LOWER(player) = LOWER(?1)");
    }
    sql.push_str(&format!(" ORDER BY created_at DESC LIMIT {cap}"));
    let mut stmt = conn.prepare(&sql)?;
    let rows = match player {
        Some(p) => stmt.query_map(params![p], map_ticket)?.collect::<Vec<_>>(),
        None => stmt.query_map([], map_ticket)?.collect::<Vec<_>>(),
    };
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

pub fn get_ticket(conn: &Connection, id: &str) -> anyhow::Result<Option<TicketRow>> {
    conn.query_row(
        &format!("SELECT {TICKET_COLS} FROM tickets WHERE id = ?1"),
        params![id],
        map_ticket,
    )
    .optional()
    .map_err(Into::into)
}

pub fn insert_ticket(
    conn: &Connection,
    id: &str,
    kind: &str,
    player: &str,
    instance_id: &str,
    subject: &str,
    body: &str,
) -> anyhow::Result<()> {
    let now = chrono::Utc::now().to_rfc3339();
    conn.execute(
        "INSERT INTO tickets (id, kind, state, player, instance_id, subject, body, created_at, updated_at, handler, resolution, notes)
         VALUES (?1, ?2, 'open', ?3, ?4, ?5, ?6, ?7, ?7, NULL, '', '[]')",
        params![id, kind, player, instance_id, subject, body, now],
    )?;
    Ok(())
}

pub fn update_ticket_state(
    conn: &Connection,
    id: &str,
    state: &str,
    handler: Option<&str>,
    resolution: &str,
) -> anyhow::Result<bool> {
    let n = conn.execute(
        "UPDATE tickets SET state = ?2, handler = COALESCE(?3, handler), resolution = ?4, updated_at = ?5 WHERE id = ?1 AND state NOT IN ('approved','rejected','closed')",
        params![id, state, handler, resolution, chrono::Utc::now().to_rfc3339()],
    )?;
    Ok(n > 0)
}

pub fn append_ticket_note(
    conn: &Connection,
    id: &str,
    who: &str,
    text: &str,
) -> anyhow::Result<bool> {
    let Some(raw) = conn
        .query_row("SELECT notes FROM tickets WHERE id=?1", params![id], |r| {
            r.get::<_, String>(0)
        })
        .optional()?
    else {
        return Ok(false);
    };
    let mut notes: Vec<serde_json::Value> = serde_json::from_str(&raw)?;
    notes.push(serde_json::json!({
        "at": chrono::Utc::now().to_rfc3339(),
        "by": who,
        "text": text
    }));
    let changed = conn.execute(
        "UPDATE tickets SET notes = ?2, updated_at = ?3 WHERE id = ?1",
        params![
            id,
            serde_json::to_string(&notes)?,
            chrono::Utc::now().to_rfc3339()
        ],
    )?;
    Ok(changed == 1)
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct ActionRow {
    pub id: String,
    pub at: String,
    pub actor: String,
    pub instance_id: String,
    pub action: String,
    pub target: String,
    pub detail: String,
    pub result: String,
}

fn map_action(r: &Row<'_>) -> rusqlite::Result<ActionRow> {
    Ok(ActionRow {
        id: r.get(0)?,
        at: r.get(1)?,
        actor: r.get(2)?,
        instance_id: r.get(3)?,
        action: r.get(4)?,
        target: r.get(5)?,
        detail: r.get(6)?,
        result: r.get(7)?,
    })
}

pub fn record_action(
    conn: &Connection,
    actor: &str,
    instance_id: &str,
    action: &str,
    target: &str,
    detail: &str,
    result: &str,
) -> anyhow::Result<String> {
    let id = crate::crypto::random_token(16);
    conn.execute(
        "INSERT INTO player_actions (id, at, actor, instance_id, action, target, detail, result)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            id,
            chrono::Utc::now().to_rfc3339(),
            actor,
            instance_id,
            action,
            target,
            detail,
            result
        ],
    )?;
    Ok(id)
}

pub fn list_actions(
    conn: &Connection,
    target: Option<&str>,
    actor: Option<&str>,
    limit: usize,
) -> anyhow::Result<Vec<ActionRow>> {
    let mut sql = String::from(
        "SELECT id, at, actor, instance_id, action, target, detail, result FROM player_actions WHERE 1 = 1",
    );
    let mut args: Vec<String> = Vec::new();
    if let Some(t) = target {
        args.push(t.to_string());
        sql.push_str(&format!(" AND LOWER(target) = LOWER(?{})", args.len()));
    }
    if let Some(a) = actor {
        args.push(a.to_string());
        sql.push_str(&format!(" AND actor = ?{}", args.len()));
    }
    sql.push_str(&format!(" ORDER BY at DESC LIMIT {}", limit.clamp(1, 2000)));
    let mut stmt = conn.prepare(&sql)?;
    let params_ref: Vec<&dyn rusqlite::ToSql> =
        args.iter().map(|s| s as &dyn rusqlite::ToSql).collect();
    let rows = stmt.query_map(params_ref.as_slice(), map_action)?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct ProfileRow {
    pub instance_id: String,
    pub name: String,
    pub uuid: Option<String>,
    pub first_seen: String,
    pub last_seen: String,
    pub last_left: Option<String>,
    pub total_secs: i64,
    pub last_world: Option<String>,
    pub last_ping_ms: Option<f64>,
    pub last_ip: Option<String>,
}

fn map_profile(r: &Row<'_>) -> rusqlite::Result<ProfileRow> {
    Ok(ProfileRow {
        instance_id: r.get(0)?,
        name: r.get(1)?,
        uuid: r.get(2)?,
        first_seen: r.get(3)?,
        last_seen: r.get(4)?,
        last_left: r.get(5)?,
        total_secs: r.get(6)?,
        last_world: r.get(7)?,
        last_ping_ms: r.get(8)?,
        last_ip: r.get(9)?,
    })
}

const PROFILE_COLS: &str = "instance_id, name, uuid, first_seen, last_seen, last_left, total_secs, last_world, last_ping_ms, last_ip";

pub fn list_profiles(
    conn: &Connection,
    instance_id: Option<&str>,
    limit: usize,
) -> anyhow::Result<Vec<ProfileRow>> {
    let mut sql = format!("SELECT {PROFILE_COLS} FROM player_profiles");
    if instance_id.is_some() {
        sql.push_str(" WHERE instance_id = ?1");
    }
    sql.push_str(&format!(
        " ORDER BY total_secs DESC LIMIT {}",
        limit.clamp(1, 5000)
    ));
    let mut stmt = conn.prepare(&sql)?;
    let rows = match instance_id {
        Some(id) => stmt
            .query_map(params![id], map_profile)?
            .collect::<Vec<_>>(),
        None => stmt.query_map([], map_profile)?.collect::<Vec<_>>(),
    };
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

pub fn find_profile(conn: &Connection, name: &str) -> anyhow::Result<Vec<ProfileRow>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {PROFILE_COLS} FROM player_profiles WHERE LOWER(name) = LOWER(?1) ORDER BY total_secs DESC"
    ))?;
    let rows = stmt.query_map(params![name], map_profile)?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

pub fn aggregate_leaderboard(
    conn: &Connection,
    limit: usize,
) -> anyhow::Result<Vec<(String, Option<String>, i64, String, String, i64)>> {
    let mut stmt = conn.prepare(
        "SELECT MIN(name), MAX(uuid), SUM(total_secs), MIN(first_seen), MAX(last_seen), COUNT(instance_id)
         FROM player_profiles
         GROUP BY LOWER(name)
         ORDER BY SUM(total_secs) DESC
         LIMIT ?1",
    )?;
    let rows = stmt.query_map(params![limit.clamp(1, 1000) as i64], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, Option<String>>(1)?,
            r.get::<_, i64>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, String>(4)?,
            r.get::<_, i64>(5)?,
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

#[cfg(test)]
mod legacy_schema {
    use super::*;
    const OLD: &str = "CREATE TABLE instances(id TEXT PRIMARY KEY, name TEXT NOT NULL, kind TEXT NOT NULL, created_at TEXT NOT NULL);
        CREATE TABLE login_attempts(id INTEGER PRIMARY KEY, username TEXT NOT NULL, at TEXT NOT NULL);
        CREATE TABLE audit_log(id INTEGER PRIMARY KEY, at TEXT NOT NULL, action TEXT NOT NULL);";
    #[test]
    fn player_time_and_scoped_bans_survive_first_insert_and_paging() {
        let conn = Connection::open_in_memory().unwrap();
        migrate(&conn).unwrap();
        for (left, add, total) in [
            (true, 123, 123),
            (false, 0, 123),
            (true, 5, 128),
            (true, 0, 128),
        ] {
            upsert_player(
                &conn, "a", "player", None, None, None, None, "now", left, add,
            )
            .unwrap();
            assert_eq!(list_players(&conn, "a").unwrap()[0].total_secs, total);
        }
        insert_ban(
            &conn,
            "first",
            "name",
            "player",
            "test",
            "test",
            None,
            &["a".into()],
            "test",
        )
        .unwrap();
        conn.execute_batch("UPDATE global_bans SET banned_at='2000-01-01'")
            .unwrap();
        for i in 1..=2001 {
            insert_ban(
                &conn,
                &i.to_string(),
                "other",
                "player",
                "test",
                "test",
                None,
                &["b".into()],
                "test",
            )
            .unwrap();
            if i >= 1999 {
                assert_eq!(active_bans_for(&conn, "a").unwrap()[0].id, "first");
            }
        }
        assert_eq!(active_bans_for(&conn, "b").unwrap().len(), 2000);
    }

    #[test]
    fn migrated_and_game_only_rules_keep_distinct_scope() {
        let conn = Connection::open_in_memory().unwrap();
        migrate(&conn).unwrap();
        conn.execute_batch("ALTER TABLE netops_rules DROP COLUMN firewall;
        INSERT INTO netops_rules(id,cidr,verdict,proto,created_at,game_ban) VALUES('old','192.0.2.9','drop','tcp','now',1)").unwrap();
        migrate(&conn).unwrap();
        let mut rule = list_netops(&conn).unwrap().pop().unwrap();
        assert!(rule.firewall);
        rule.id = "new".into();
        rule.firewall = false;
        insert_netops(&conn, &rule).unwrap();
        migrate(&conn).unwrap();
        mark_netops_applied(&conn, true, None).unwrap();
        for row in list_netops(&conn).unwrap() {
            assert_eq!(row.firewall, row.id == "old");
            assert_eq!(row.applied, row.firewall);
        }
    }

    #[test]
    fn terminal_tickets_and_invalid_notes_are_preserved() {
        let conn = Connection::open_in_memory().unwrap();
        migrate(&conn).unwrap();
        insert_ticket(
            &conn, "one", "test", "player", "instance", "subject", "body",
        )
        .unwrap();
        conn.execute_batch("UPDATE tickets SET notes='{}'").unwrap();
        assert!(append_ticket_note(&conn, "one", "owner", "text").is_err());
        assert_eq!(
            get_ticket(&conn, "one").unwrap().unwrap().notes,
            serde_json::json!({})
        );
        assert!(update_ticket_state(&conn, "one", "approved", None, "first").unwrap());
        assert!(!update_ticket_state(&conn, "one", "rejected", None, "second").unwrap());
        assert_eq!(
            get_ticket(&conn, "one").unwrap().unwrap().resolution,
            "first"
        );
    }

    #[test]
    fn owner_lookup_follows_role_changes_without_reopening_setup() {
        let conn = Connection::open_in_memory().unwrap();
        migrate(&conn).unwrap();
        insert_admin(&conn, "reader", "hash", "observer", "now").unwrap();
        assert!(!crate::auth::setup_required(&conn).unwrap());
        insert_admin(&conn, "owner", "hash", "superadmin", "now").unwrap();
        assert_eq!(superadmin(&conn).unwrap().unwrap().username, "owner");
    }

    #[test]
    fn upgrade_and_reopen() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(OLD).unwrap();
        db.execute_batch(
            "INSERT INTO login_attempts VALUES (1,'Alice','2026-01-01'),(2,'alice','2026-01-02');
            INSERT INTO audit_log VALUES(1,'2026-01-01','login')",
        )
        .unwrap();
        migrate(&db).unwrap();
        migrate(&db).unwrap();
        assert!(load_instances(&db).unwrap().is_empty());
        assert_eq!(login_attempts(&db, "ALICE").unwrap().0, 2);
        let actor: String = db
            .query_row("SELECT actor FROM audit_log WHERE id=1", [], |r| r.get(0))
            .unwrap();
        assert_eq!(actor, "legacy");
        db.execute("INSERT INTO instances VALUES ('a','local','{}')", [])
            .unwrap();
    }
    #[test]
    fn populated_metadata_is_preserved() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(OLD).unwrap();
        db.execute_batch("INSERT INTO instances VALUES ('a','keep','game','2026')")
            .unwrap();
        assert!(
            migrate(&db)
                .unwrap_err()
                .to_string()
                .contains("missing payload")
        );
        let name: String = db
            .query_row("SELECT name FROM instances", [], |r| r.get(0))
            .unwrap();
        assert_eq!(name, "keep");
    }
}
