//! Synchronous database boundary used by the existing control-plane repositories.
//! Remote connections own a separate runtime thread. A checked-out connection
//! keeps its transaction on one server, including during a failover.

use rusqlite::types::{FromSql, ToSql, ToSqlOutput, Value, ValueRef};
use sqlx::{Column, Connection as _, Executor, Row as _, Statement as _, TypeInfo};
use std::{path::Path, sync::mpsc, time::Duration};

pub use rusqlite::{OptionalExtension, Result, TransactionBehavior, params};

#[derive(Clone, Copy, Debug, serde::Deserialize, serde::Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum DatabaseKind {
    #[serde(alias = "postgres", alias = "pgsql")]
    Postgresql,
    Sqlite,
    Mysql,
}

fn error(message: impl Into<String>) -> rusqlite::Error {
    rusqlite::Error::ToSqlConversionFailure(Box::new(std::io::Error::other(message.into())))
}

fn sql_error(error_value: sqlx::Error) -> rusqlite::Error {
    // Never include the connection URI in diagnostics or API responses.
    error(format!("database operation failed: {error_value}"))
}

pub trait Params {
    fn values(self) -> Result<Vec<Value>>;
}

impl Params for [(); 0] {
    fn values(self) -> Result<Vec<Value>> {
        Ok(Vec::new())
    }
}

impl Params for &[&dyn ToSql] {
    fn values(self) -> Result<Vec<Value>> {
        self.iter()
            .map(|param| match param.to_sql()? {
                ToSqlOutput::Borrowed(value) => Value::try_from(value)
                    .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e))),
                ToSqlOutput::Owned(value) => Ok(value),
                _ => Err(error("unsupported database parameter")),
            })
            .collect()
    }
}

impl Params for Vec<Value> {
    fn values(self) -> Result<Vec<Value>> {
        Ok(self)
    }
}

pub struct Row<'a> {
    names: &'a [String],
    values: &'a [Value],
}

pub trait RowIndex {
    fn index(self, names: &[String]) -> Result<usize>;
}

impl RowIndex for usize {
    fn index(self, names: &[String]) -> Result<usize> {
        if self < names.len() {
            Ok(self)
        } else {
            Err(rusqlite::Error::InvalidColumnIndex(self))
        }
    }
}

impl RowIndex for &str {
    fn index(self, names: &[String]) -> Result<usize> {
        names
            .iter()
            .position(|name| name.eq_ignore_ascii_case(self))
            .ok_or_else(|| rusqlite::Error::InvalidColumnName(self.to_string()))
    }
}

impl Row<'_> {
    pub fn get<I: RowIndex, T: FromSql>(&self, index: I) -> Result<T> {
        let index = index.index(self.names)?;
        let value = ValueRef::from(&self.values[index]);
        T::column_result(value).map_err(|e| {
            rusqlite::Error::FromSqlConversionFailure(index, value.data_type(), Box::new(e))
        })
    }
}

struct Rows {
    names: Vec<String>,
    values: Vec<Vec<Value>>,
}

pub struct Connection {
    inner: Inner,
}

enum Inner {
    Sqlite(rusqlite::Connection),
    Remote(Remote),
}

impl Connection {
    pub fn open(path: &Path) -> Result<Self> {
        Ok(Self {
            inner: Inner::Sqlite(rusqlite::Connection::open(path)?),
        })
    }

    pub fn open_with_flags(path: &Path, flags: rusqlite::OpenFlags) -> Result<Self> {
        Ok(Self {
            inner: Inner::Sqlite(rusqlite::Connection::open_with_flags(path, flags)?),
        })
    }

    #[cfg(test)]
    pub fn open_in_memory() -> Result<Self> {
        Ok(Self {
            inner: Inner::Sqlite(rusqlite::Connection::open_in_memory()?),
        })
    }

    pub fn remote(kind: DatabaseKind, url: &str, endpoint: usize) -> Result<Self> {
        Ok(Self {
            inner: Inner::Remote(Remote::connect(kind, url, endpoint)?),
        })
    }

    pub fn kind(&self) -> DatabaseKind {
        match &self.inner {
            Inner::Sqlite(_) => DatabaseKind::Sqlite,
            Inner::Remote(remote) => remote.kind,
        }
    }

    pub fn endpoint(&self) -> usize {
        match &self.inner {
            Inner::Sqlite(_) => 0,
            Inner::Remote(remote) => remote.endpoint,
        }
    }

    pub fn writable(&self) -> Result<bool> {
        match self.kind() {
            DatabaseKind::Sqlite => self.query_row("SELECT 1", [], |r| r.get(0)),
            DatabaseKind::Postgresql => self.query_row("SELECT (NOT pg_is_in_recovery()) AND current_setting('transaction_read_only') = 'off'", [], |r| r.get(0)),
            DatabaseKind::Mysql => self.query_row("SELECT @@global.read_only = 0 AND @@global.super_read_only = 0 AND @@session.transaction_read_only = 0", [], |r| r.get(0)),
        }
    }

    pub fn init_sqlite(&self) -> Result<()> {
        if let Inner::Sqlite(conn) = &self.inner {
            conn.pragma_update(None, "foreign_keys", "ON")?;
            conn.pragma_update(None, "journal_mode", "WAL")?;
            conn.pragma_update(None, "busy_timeout", 15000)?;
        }
        Ok(())
    }

    pub fn execute<P: Params>(&self, sql: &str, params: P) -> Result<usize> {
        let values = params.values()?;
        match &self.inner {
            Inner::Sqlite(conn) => conn.execute(sql, rusqlite::params_from_iter(values.iter())),
            Inner::Remote(remote) => match remote.call(sql, values, false)? {
                Reply::Affected(n) => Ok(n as usize),
                _ => Err(error("invalid database response")),
            },
        }
    }

    pub fn execute_batch(&self, sql: &str) -> Result<()> {
        match &self.inner {
            Inner::Sqlite(conn) => conn.execute_batch(sql),
            Inner::Remote(_) => {
                for statement in sql.split(';').map(str::trim).filter(|s| !s.is_empty()) {
                    self.execute(statement, [])?;
                }
                Ok(())
            }
        }
    }

    fn rows(&self, sql: &str, values: Vec<Value>) -> Result<Rows> {
        match &self.inner {
            Inner::Sqlite(conn) => {
                let mut statement = conn.prepare(sql)?;
                let names = statement
                    .column_names()
                    .map(str::to_owned)
                    .collect::<Vec<_>>();
                let length = names.len();
                let values = statement
                    .query_map(rusqlite::params_from_iter(values.iter()), |row| {
                        (0..length)
                            .map(|index| row.get::<_, Value>(index))
                            .collect::<Result<Vec<_>>>()
                    })?
                    .collect::<Result<Vec<_>>>()?;
                Ok(Rows { names, values })
            }
            Inner::Remote(remote) => match remote.call(sql, values, true)? {
                Reply::Rows(rows) => Ok(rows),
                _ => Err(error("invalid database response")),
            },
        }
    }

    pub fn query_row<P: Params, T>(
        &self,
        sql: &str,
        params: P,
        map: impl FnOnce(&Row<'_>) -> Result<T>,
    ) -> Result<T> {
        let rows = self.rows(sql, params.values()?)?;
        let values = rows
            .values
            .first()
            .ok_or(rusqlite::Error::QueryReturnedNoRows)?;
        map(&Row {
            names: &rows.names,
            values,
        })
    }

    pub fn prepare<'a>(&'a self, sql: &str) -> Result<Prepared<'a>> {
        Ok(Prepared {
            conn: self,
            sql: sql.to_string(),
        })
    }

    pub fn transaction_with_behavior(
        &self,
        behavior: TransactionBehavior,
    ) -> Result<Transaction<'_>> {
        let sql = match (self.kind(), behavior) {
            (DatabaseKind::Sqlite, TransactionBehavior::Immediate) => "BEGIN IMMEDIATE",
            (DatabaseKind::Sqlite, TransactionBehavior::Exclusive) => "BEGIN EXCLUSIVE",
            _ => "BEGIN",
        };
        self.execute_batch(sql)?;
        let tx = Transaction {
            conn: self,
            committed: false,
        };
        if self.kind() != DatabaseKind::Sqlite && !matches!(behavior, TransactionBehavior::Deferred)
        {
            // SQLite's immediate transactions serialize writes. Use a common
            // deployment row to preserve that guarantee on server databases.
            tx.query_row(
                "SELECT id FROM panel_settings WHERE id = 1 FOR UPDATE",
                [],
                |r| r.get::<_, i64>(0),
            )?;
        }
        Ok(tx)
    }

    pub fn unchecked_transaction(&self) -> Result<Transaction<'_>> {
        self.transaction_with_behavior(TransactionBehavior::Deferred)
    }

    pub fn transaction(&self) -> Result<Transaction<'_>> {
        self.unchecked_transaction()
    }
}

pub struct Prepared<'a> {
    conn: &'a Connection,
    sql: String,
}

impl Prepared<'_> {
    pub fn execute<P: Params>(&mut self, params: P) -> Result<usize> {
        self.conn.execute(&self.sql, params)
    }
    pub fn query_map<P: Params, T>(
        &mut self,
        params: P,
        mut map: impl FnMut(&Row<'_>) -> Result<T>,
    ) -> Result<std::vec::IntoIter<Result<T>>> {
        let rows = self.conn.rows(&self.sql, params.values()?)?;
        Ok(rows
            .values
            .iter()
            .map(|values| {
                map(&Row {
                    names: &rows.names,
                    values,
                })
            })
            .collect::<Vec<_>>()
            .into_iter())
    }
}

pub struct Transaction<'a> {
    conn: &'a Connection,
    committed: bool,
}

impl std::ops::Deref for Transaction<'_> {
    type Target = Connection;
    fn deref(&self) -> &Self::Target {
        self.conn
    }
}

impl Transaction<'_> {
    pub fn commit(mut self) -> Result<()> {
        self.conn.execute_batch("COMMIT")?;
        self.committed = true;
        Ok(())
    }
}

impl Drop for Transaction<'_> {
    fn drop(&mut self) {
        if !self.committed {
            let _ = self.conn.execute_batch("ROLLBACK");
        }
    }
}

// Convert only the placeholder syntax of the repository's parameterized
// queries. Quoted SQL literals are copied verbatim.
fn placeholders(sql: &str, values: Vec<Value>, kind: DatabaseKind) -> Result<(String, Vec<Value>)> {
    let mut result = String::with_capacity(sql.len());
    let mut ordered = Vec::new();
    let mut chars = sql.chars().peekable();
    let mut quote = None;
    let mut next = 0usize;
    while let Some(ch) = chars.next() {
        if let Some(delimiter) = quote {
            result.push(ch);
            if ch == delimiter {
                if chars.peek() == Some(&delimiter) {
                    result.push(chars.next().unwrap());
                } else {
                    quote = None;
                }
            }
        } else if ch == '\'' || ch == '"' || ch == '`' {
            quote = Some(ch);
            result.push(ch);
        } else if ch == '?' {
            let mut digits = String::new();
            while chars.peek().is_some_and(|c| c.is_ascii_digit()) {
                digits.push(chars.next().unwrap());
            }
            let index = if digits.is_empty() {
                next
            } else {
                digits
                    .parse::<usize>()
                    .ok()
                    .and_then(|n| n.checked_sub(1))
                    .ok_or_else(|| error("invalid SQL parameter index"))?
            };
            next = next.max(index + 1);
            let value = values
                .get(index)
                .ok_or_else(|| error("missing SQL parameter"))?;
            if kind == DatabaseKind::Postgresql {
                result.push_str(&format!("${}", index + 1));
            } else {
                result.push('?');
                ordered.push(value.clone());
            }
        } else {
            result.push(ch);
        }
    }
    if next != values.len() {
        return Err(error("incorrect SQL parameter count"));
    }
    Ok((
        result,
        if kind == DatabaseKind::Postgresql {
            values
        } else {
            ordered
        },
    ))
}

fn dialect(sql: &str, kind: DatabaseKind) -> (String, bool) {
    let mut sql = sql.to_string();
    let mut ignore_duplicate = false;
    if kind == DatabaseKind::Postgresql {
        if sql.contains("INSERT OR IGNORE INTO") {
            sql = sql.replace("INSERT OR IGNORE INTO", "INSERT INTO") + " ON CONFLICT DO NOTHING";
        }
        sql = sql.replace(
            "ON CONFLICT(instance_id, name)",
            "ON CONFLICT(instance_id, lower(name))",
        );
        sql = sql.replace("SUM(total_secs)", "CAST(SUM(total_secs) AS BIGINT)");
    } else if kind == DatabaseKind::Mysql {
        if sql.contains("automations") && !sql.starts_with("CREATE TABLE") {
            let condition = regex::Regex::new(r"\bcondition\b").unwrap();
            sql = condition.replace_all(&sql, "`condition`").into_owned();
        }
        if sql.contains("INSERT OR IGNORE INTO") {
            sql = sql.replace("INSERT OR IGNORE INTO", "INSERT INTO");
            ignore_duplicate = true;
        }
        if let Some(offset) = sql.find("ON CONFLICT(") {
            let tail = &sql[offset..];
            if tail.ends_with("DO NOTHING") {
                sql.truncate(offset);
                ignore_duplicate = true;
            } else if let Some(update) = tail.split_once("DO UPDATE SET") {
                let excluded = regex::Regex::new(r"excluded\.([a-z_]+)").unwrap();
                sql = format!(
                    "{}ON DUPLICATE KEY UPDATE{}",
                    &sql[..offset],
                    excluded.replace_all(update.1, "VALUES($1)")
                );
            }
        }
        sql = sql.replace("SUM(total_secs)", "CAST(SUM(total_secs) AS SIGNED)");
    }
    (sql, ignore_duplicate)
}

enum Reply {
    Rows(Rows),
    Affected(u64),
}

struct Request {
    sql: String,
    values: Vec<Value>,
    query: bool,
    ignore_duplicate: bool,
    timeout: Duration,
    reply: mpsc::Sender<Result<Reply>>,
}

struct Remote {
    kind: DatabaseKind,
    endpoint: usize,
    sender: mpsc::Sender<Request>,
}

enum NativeConnection {
    Postgres(sqlx::PgConnection),
    Mysql(sqlx::MySqlConnection),
}

impl Remote {
    fn connect(kind: DatabaseKind, url: &str, endpoint: usize) -> Result<Self> {
        let url = url.to_string();
        let (sender, receiver) = mpsc::channel::<Request>();
        let (ready, status) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("cocktail-db".into())
            .spawn(move || {
                let runtime = match tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                {
                    Ok(runtime) => runtime,
                    Err(e) => {
                        let _ = ready.send(Err(error(e.to_string())));
                        return;
                    }
                };
                let connected = runtime.block_on(async {
                    tokio::time::timeout(Duration::from_secs(4), async {
                        match kind {
                            DatabaseKind::Postgresql => sqlx::PgConnection::connect(&url)
                                .await
                                .map(NativeConnection::Postgres),
                            DatabaseKind::Mysql => sqlx::MySqlConnection::connect(&url)
                                .await
                                .map(NativeConnection::Mysql),
                            DatabaseKind::Sqlite => unreachable!(),
                        }
                    })
                    .await
                });
                let mut conn = match connected {
                    Ok(Ok(conn)) => conn,
                    _ => {
                        let _ = ready.send(Err(error("database endpoint connection failed")));
                        return;
                    }
                };
                if ready.send(Ok(())).is_err() {
                    return;
                }
                while let Ok(request) = receiver.recv() {
                    let result = runtime.block_on(async {
                        tokio::time::timeout(request.timeout, execute_remote(&mut conn, &request))
                            .await
                    });
                    match result {
                        Ok(result) => {
                            let _ = request.reply.send(result);
                        }
                        Err(_) => {
                            let _ = request
                                .reply
                                .send(Err(error("database operation timed out")));
                            break;
                        }
                    }
                }
            })
            .map_err(|e| error(e.to_string()))?;
        status
            .recv()
            .map_err(|_| error("database worker stopped"))??;
        Ok(Self {
            kind,
            endpoint,
            sender,
        })
    }

    fn call(&self, sql: &str, values: Vec<Value>, query: bool) -> Result<Reply> {
        let (sql, ignore_duplicate) = dialect(sql, self.kind);
        let (sql, values) = placeholders(&sql, values, self.kind)?;
        let (reply, receiver) = mpsc::channel();
        let timeout = if sql.contains("pg_is_in_recovery()")
            || sql.contains("@@global.read_only")
            || sql.starts_with("SELECT cluster_id FROM cocktail_db_identity")
        {
            Duration::from_secs(3)
        } else {
            Duration::from_secs(20)
        };
        self.sender
            .send(Request {
                sql,
                values,
                query,
                ignore_duplicate,
                timeout,
                reply,
            })
            .map_err(|_| error("database connection closed"))?;
        receiver
            .recv()
            .map_err(|_| error("database connection closed"))?
    }
}

async fn execute_remote(conn: &mut NativeConnection, request: &Request) -> Result<Reply> {
    match conn {
        NativeConnection::Postgres(conn) => {
            let statement = conn.prepare(&request.sql).await.map_err(sql_error)?;
            let Some(sqlx::Either::Left(types)) = statement.parameters() else {
                return Err(error("missing PostgreSQL parameter types"));
            };
            let types = types.to_vec();
            if types.len() != request.values.len() {
                return Err(error("incorrect PostgreSQL parameter count"));
            }
            let mut query = sqlx::query::<sqlx::Postgres>(&request.sql);
            for (value, ty) in request.values.iter().zip(types.iter()) {
                query = match value {
                    Value::Null => match ty.name() {
                        "INT8" => query.bind(Option::<i64>::None),
                        "INT4" => query.bind(Option::<i32>::None),
                        "INT2" => query.bind(Option::<i16>::None),
                        "FLOAT8" => query.bind(Option::<f64>::None),
                        "FLOAT4" => query.bind(Option::<f32>::None),
                        "BOOL" => query.bind(Option::<bool>::None),
                        "BYTEA" => query.bind(Option::<Vec<u8>>::None),
                        _ => query.bind(Option::<String>::None),
                    },
                    Value::Integer(value) => match ty.name() {
                        "INT4" => query.bind(
                            i32::try_from(*value)
                                .map_err(|_| error("integer parameter out of range"))?,
                        ),
                        "INT2" => query.bind(
                            i16::try_from(*value)
                                .map_err(|_| error("integer parameter out of range"))?,
                        ),
                        "BOOL" => query.bind(*value != 0),
                        _ => query.bind(*value),
                    },
                    Value::Real(value) => query.bind(*value),
                    Value::Text(value) => query.bind(value.as_str()),
                    Value::Blob(value) => query.bind(value.as_slice()),
                };
            }
            if request.query {
                let rows = query.fetch_all(&mut *conn).await.map_err(sql_error)?;
                let names = rows
                    .first()
                    .map(|r| r.columns().iter().map(|c| c.name().to_string()).collect())
                    .unwrap_or_default();
                let values = rows.iter().map(pg_values).collect::<Result<Vec<_>>>()?;
                Ok(Reply::Rows(Rows { names, values }))
            } else {
                Ok(Reply::Affected(
                    query
                        .execute(&mut *conn)
                        .await
                        .map_err(sql_error)?
                        .rows_affected(),
                ))
            }
        }
        NativeConnection::Mysql(conn) => {
            let mut query = sqlx::query::<sqlx::MySql>(&request.sql);
            for value in &request.values {
                query = match value {
                    Value::Null => query.bind(Option::<String>::None),
                    Value::Integer(value) => query.bind(*value),
                    Value::Real(value) => query.bind(*value),
                    Value::Text(value) => query.bind(value.as_str()),
                    Value::Blob(value) => query.bind(value.as_slice()),
                };
            }
            if request.query {
                let rows = query.fetch_all(&mut *conn).await.map_err(sql_error)?;
                let names = rows
                    .first()
                    .map(|r| r.columns().iter().map(|c| c.name().to_string()).collect())
                    .unwrap_or_default();
                let values = rows.iter().map(mysql_values).collect::<Result<Vec<_>>>()?;
                Ok(Reply::Rows(Rows { names, values }))
            } else {
                // MySQL accepts transaction control through its text protocol,
                // not through the prepared-statement protocol.
                let result = if request.values.is_empty() {
                    conn.execute(request.sql.as_str()).await
                } else {
                    query.execute(&mut *conn).await
                };
                match result {
                    Ok(result) => Ok(Reply::Affected(result.rows_affected())),
                    Err(sqlx::Error::Database(e))
                        if request.ignore_duplicate && e.is_unique_violation() =>
                    {
                        Ok(Reply::Affected(0))
                    }
                    Err(e) => Err(sql_error(e)),
                }
            }
        }
    }
}

fn pg_values(row: &sqlx::postgres::PgRow) -> Result<Vec<Value>> {
    row.columns()
        .iter()
        .enumerate()
        .map(|(i, col)| {
            let value = match col.type_info().name() {
                "INT8" => row
                    .try_get::<Option<i64>, _>(i)
                    .map(|v| v.map(Value::Integer)),
                "INT4" => row
                    .try_get::<Option<i32>, _>(i)
                    .map(|v| v.map(|v| Value::Integer(v.into()))),
                "INT2" => row
                    .try_get::<Option<i16>, _>(i)
                    .map(|v| v.map(|v| Value::Integer(v.into()))),
                "BOOL" => row
                    .try_get::<Option<bool>, _>(i)
                    .map(|v| v.map(|v| Value::Integer(v.into()))),
                "FLOAT8" => row.try_get::<Option<f64>, _>(i).map(|v| v.map(Value::Real)),
                "FLOAT4" => row
                    .try_get::<Option<f32>, _>(i)
                    .map(|v| v.map(|v| Value::Real(v.into()))),
                "BYTEA" => row
                    .try_get::<Option<Vec<u8>>, _>(i)
                    .map(|v| v.map(Value::Blob)),
                _ => row
                    .try_get_unchecked::<Option<String>, _>(i)
                    .map(|v| v.map(Value::Text)),
            }
            .map_err(sql_error)?;
            Ok(value.unwrap_or(Value::Null))
        })
        .collect()
}

fn mysql_values(row: &sqlx::mysql::MySqlRow) -> Result<Vec<Value>> {
    row.columns()
        .iter()
        .enumerate()
        .map(|(i, col)| {
            let value = match col.type_info().name() {
                "TINYINT" | "SMALLINT" | "MEDIUMINT" | "INT" | "BIGINT" | "TINYINT UNSIGNED"
                | "SMALLINT UNSIGNED" | "MEDIUMINT UNSIGNED" | "INT UNSIGNED"
                | "BIGINT UNSIGNED" | "BOOLEAN" => row
                    .try_get_unchecked::<Option<i64>, _>(i)
                    .map(|v| v.map(Value::Integer)),
                "DOUBLE" => row
                    .try_get_unchecked::<Option<f64>, _>(i)
                    .map(|v| v.map(Value::Real)),
                "FLOAT" => row
                    .try_get_unchecked::<Option<f32>, _>(i)
                    .map(|v| v.map(|v| Value::Real(v.into()))),
                "BINARY" | "VARBINARY" | "BLOB" | "TINYBLOB" | "MEDIUMBLOB" | "LONGBLOB" => {
                    row.try_get_unchecked::<Option<Vec<u8>>, _>(i).map(|v| {
                        v.map(|bytes| match String::from_utf8(bytes) {
                            Ok(text) => Value::Text(text),
                            Err(error) => Value::Blob(error.into_bytes()),
                        })
                    })
                }
                _ => row
                    .try_get_unchecked::<Option<String>, _>(i)
                    .map(|v| v.map(Value::Text)),
            }
            .map_err(sql_error)?;
            Ok(value.unwrap_or(Value::Null))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placeholders_preserve_literals_and_repeated_parameters() {
        let values = vec![Value::Integer(5), Value::Text("hello".into())];
        let (pg, bound) = placeholders(
            "SELECT ?2, ?1, '?1', ?2",
            values.clone(),
            DatabaseKind::Postgresql,
        )
        .unwrap();
        assert_eq!(pg, "SELECT $2, $1, '?1', $2");
        assert_eq!(bound, values);
        let (mysql, bound) = placeholders(
            "SELECT ?2, ?1, '?1', ?2",
            values.clone(),
            DatabaseKind::Mysql,
        )
        .unwrap();
        assert_eq!(mysql, "SELECT ?, ?, '?1', ?");
        assert_eq!(
            bound,
            vec![values[1].clone(), values[0].clone(), values[1].clone()]
        );
    }

    #[test]
    fn mysql_duplicate_does_not_suppress_other_insert_errors() {
        let (sql, ignore_duplicate) = dialect(
            "INSERT INTO jobs (id) VALUES (?1) ON CONFLICT(id) DO NOTHING",
            DatabaseKind::Mysql,
        );
        assert!(ignore_duplicate);
        assert!(!sql.contains("IGNORE"));
        let (sql, ignore_duplicate) = dialect(
            "INSERT INTO jobs (id,result) VALUES (?1,?2) ON CONFLICT(id) DO UPDATE SET result = excluded.result",
            DatabaseKind::Mysql,
        );
        assert!(!ignore_duplicate);
        assert!(sql.contains("ON DUPLICATE KEY UPDATE result = VALUES(result)"));
    }
}
