//! Cocktail System P1：Job 内核（控制面侧）。
//!
//! 这一层只负责三件事：
//!
//! 1. 把一次操作落成带幂等键的 `jobs` 行（写前日志）；
//! 2. 执行操作并记录 `queued → running → succeeded/failed` 事件；
//! 3. 控制面重启后把未完成 Job 收敛到 `cancelled` / `unknown`。
//!
//! 执行仍然是同步的（embedded 模式）：HTTP 请求等待操作完成，但过程中
//! 有完整记录。未来 Scheduler/Allocator 会替换 [`run`] 的派发部分，
//! 状态机与表结构不变。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::db_backend::{Connection, OptionalExtension, Row, params};
use anyhow::Context;
use chrono::{DateTime, Utc};
use cocktail_unit::{Job, JobAction, JobState, idempotency_key};
use serde::{Serialize, de::DeserializeOwned};
use tokio::sync::OwnedMutexGuard;
use uuid::Uuid;

use crate::db::TryConn;
use crate::state::SharedState;

/// 从请求头取 `Idempotency-Key`。空值视为未提供。
pub fn client_key(headers: &axum::http::HeaderMap) -> Option<&str> {
    headers
        .get("idempotency-key")
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

/// `COCKTAIL_JOBS=0` 关闭 Job 日志，回退到直接调用旧实现。
pub fn enabled() -> bool {
    match std::env::var("COCKTAIL_JOBS") {
        Ok(raw) => !matches!(
            raw.trim().to_ascii_lowercase().as_str(),
            "0" | "false" | "off" | "no"
        ),
        Err(_) => true,
    }
}

/// 单个 Job 的执行预算：默认 30 分钟（B-06），可用
/// `COCKTAIL_JOB_TIMEOUT_SECS` 覆盖（测试/运维可调小）。
fn job_timeout() -> Duration {
    let secs = std::env::var("COCKTAIL_JOB_TIMEOUT_SECS")
        .ok()
        .and_then(|raw| raw.trim().parse::<u64>().ok())
        .filter(|secs| *secs > 0)
        .unwrap_or(1800);
    Duration::from_secs(secs)
}

/// 运行中取消标志（内存态）。cancel() 置位，run() 的 watchdog 轮询到后
/// 收敛为 cancelled；进程重启后靠 [`recover`] 的 Unknown 收敛兜底。
static CANCEL_FLAGS: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn cancel_requested(job_id: &str) -> bool {
    let flags = CANCEL_FLAGS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    flags.iter().any(|id| id == job_id)
}

fn clear_cancel_flag(job_id: &str) {
    let mut flags = CANCEL_FLAGS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    flags.retain(|id| id != job_id);
}

/// 写 deadline_at（表已有列，但 `Job` 结构在 cocktail-unit 里，不能加字段）。
fn set_deadline(conn: &Connection, job_id: &str, deadline: DateTime<Utc>) -> anyhow::Result<()> {
    conn.execute(
        "UPDATE jobs SET deadline_at = ?1 WHERE id = ?2",
        params![deadline.to_rfc3339(), job_id],
    )?;
    Ok(())
}

/// 读取 deadline_at 供 API 暴露（`Job` 序列化里没有这个字段）。
pub fn deadline_of(conn: &Connection, id: &str) -> Option<String> {
    // query_row 对 nullable 列返回 Result<Option<String>>；无行时 Err →
    // ok() 后一层 flatten 掉行错误，再一层 flatten 掉 NULL。
    conn.query_row(
        "SELECT deadline_at FROM jobs WHERE id = ?1",
        params![id],
        |row| row.get::<_, Option<String>>(0),
    )
    .ok()
    .flatten()
}

const JOB_COLUMNS: &str = "id, unit_id, action, generation, parent_id, replica, state, \
     blocked_reason, priority, node_id, allocation_id, idempotency_key, attempts, \
     max_attempts, created_at, started_at, finished_at, error, result, actor, actor_role";

// ---------------------------------------------------------------------------
// 查询/写入
// ---------------------------------------------------------------------------

fn parse_action(raw: &str) -> rusqlite::Result<JobAction> {
    JobAction::parse(raw).ok_or_else(|| {
        rusqlite::Error::FromSqlConversionFailure(
            2,
            rusqlite::types::Type::Text,
            format!("unknown job action: {raw}").into(),
        )
    })
}

fn parse_state(raw: &str) -> rusqlite::Result<JobState> {
    JobState::parse(raw).ok_or_else(|| {
        rusqlite::Error::FromSqlConversionFailure(
            6,
            rusqlite::types::Type::Text,
            format!("unknown job state: {raw}").into(),
        )
    })
}

fn parse_time(raw: Option<String>, idx: usize) -> rusqlite::Result<Option<DateTime<Utc>>> {
    raw.map(|raw| {
        DateTime::parse_from_rfc3339(&raw)
            .map(|dt| dt.with_timezone(&Utc))
            .map_err(|e| {
                rusqlite::Error::FromSqlConversionFailure(
                    idx,
                    rusqlite::types::Type::Text,
                    Box::new(e),
                )
            })
    })
    .transpose()
}

fn read_job(row: &Row<'_>) -> rusqlite::Result<Job> {
    Ok(Job {
        id: row.get("id")?,
        unit: row.get::<_, Option<String>>("unit_id")?.unwrap_or_default(),
        action: parse_action(&row.get::<_, String>("action")?)?,
        generation: row.get::<_, i64>("generation")?.max(0) as u64,
        parent: row.get("parent_id")?,
        replica: row.get::<_, Option<i64>>("replica")?.map(|v| v as u32),
        state: parse_state(&row.get::<_, String>("state")?)?,
        blocked_reason: row.get("blocked_reason")?,
        priority: row.get::<_, i64>("priority")?.clamp(0, 255) as u8,
        node: row.get("node_id")?,
        allocation: row.get("allocation_id")?,
        idempotency_key: row.get("idempotency_key")?,
        attempts: row.get::<_, i64>("attempts")?.max(0) as u32,
        max_attempts: row.get::<_, i64>("max_attempts")?.max(1) as u32,
        created_at: parse_time(Some(row.get("created_at")?), 14)?.unwrap_or_else(Utc::now),
        started_at: parse_time(row.get("started_at")?, 15)?,
        finished_at: parse_time(row.get("finished_at")?, 16)?,
        error: row.get("error")?,
        result: row.get("result")?,
        actor: row.get("actor")?,
        actor_role: row.get("actor_role")?,
    })
}

/// 插入 Job。返回 `true` 表示新行；`false` 表示幂等键已存在。
#[cfg(test)]
pub fn insert(conn: &Connection, job: &Job) -> anyhow::Result<bool> {
    insert_with_client(conn, job, None)
}

fn insert_with_client(
    conn: &Connection,
    job: &Job,
    client_key: Option<&str>,
) -> anyhow::Result<bool> {
    let changed = conn.execute(
        "INSERT INTO jobs (
            id, unit_id, action, generation, parent_id, replica, state, blocked_reason,
            priority, node_id, allocation_id, idempotency_key, attempts, max_attempts,
            created_at, started_at, finished_at, error, result, actor, actor_role, client_key
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15,
                   ?16, ?17, ?18, ?19, ?20, ?21, ?22) ON CONFLICT(idempotency_key) DO NOTHING",
        params![
            &job.id,
            job.unit.as_str(),
            job.action.as_str(),
            job.generation as i64,
            job.parent.as_deref(),
            job.replica.map(i64::from),
            job.state.as_str(),
            job.blocked_reason.as_deref(),
            i64::from(job.priority),
            job.node.as_deref(),
            job.allocation.as_deref(),
            &job.idempotency_key,
            i64::from(job.attempts),
            i64::from(job.max_attempts),
            job.created_at.to_rfc3339(),
            job.started_at.map(|t| t.to_rfc3339()),
            job.finished_at.map(|t| t.to_rfc3339()),
            job.error.as_deref(),
            job.result.as_deref(),
            job.actor.as_deref(),
            job.actor_role.as_deref(),
            client_key,
        ],
    )?;
    Ok(changed == 1)
}

#[cfg(test)]
pub fn by_key(conn: &Connection, key: &str) -> anyhow::Result<Option<Job>> {
    let sql = format!("SELECT {JOB_COLUMNS} FROM jobs WHERE idempotency_key = ?1");
    Ok(conn.query_row(&sql, params![key], read_job).optional()?)
}

pub fn get(conn: &Connection, id: &str) -> anyhow::Result<Option<Job>> {
    let sql = format!("SELECT {JOB_COLUMNS} FROM jobs WHERE id = ?1");
    Ok(conn.query_row(&sql, params![id], read_job).optional()?)
}

/// 按 `expected` 做乐观并发更新；返回 `false` 表示状态已被其他执行者推进。
fn persist(
    conn: &crate::db_backend::Transaction<'_>,
    job: &Job,
    expected: JobState,
) -> anyhow::Result<bool> {
    cocktail_unit::ensure_transition(expected, job.state)?;
    anyhow::ensure!(expected != job.state, "job state unchanged");
    let changed = conn.execute(
        "UPDATE jobs SET
            unit_id = ?1, action = ?2, generation = ?3, parent_id = ?4, replica = ?5,
            state = ?6, blocked_reason = ?7, priority = ?8, node_id = ?9,
            allocation_id = ?10, attempts = ?11, max_attempts = ?12,
            started_at = ?13, finished_at = ?14, error = ?15, result = ?16,
            actor = ?17, actor_role = ?18
         WHERE id = ?19 AND state = ?20",
        params![
            job.unit.as_str(),
            job.action.as_str(),
            job.generation as i64,
            job.parent.as_deref(),
            job.replica.map(i64::from),
            job.state.as_str(),
            job.blocked_reason.as_deref(),
            i64::from(job.priority),
            job.node.as_deref(),
            job.allocation.as_deref(),
            i64::from(job.attempts),
            i64::from(job.max_attempts),
            job.started_at.map(|t| t.to_rfc3339()),
            job.finished_at.map(|t| t.to_rfc3339()),
            job.error.as_deref(),
            job.result.as_deref(),
            job.actor.as_deref(),
            job.actor_role.as_deref(),
            &job.id,
            expected.as_str(),
        ],
    )?;
    if changed != 1 {
        return Ok(false);
    }
    conn.execute(
        "INSERT INTO job_events (at, job_id, unit_id, kind, data) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            Utc::now().to_rfc3339(),
            &job.id,
            &job.unit,
            job.state.as_str(),
            job.error.as_deref()
        ],
    )?;
    Ok(true)
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct JobEvent {
    pub seq: i64,
    pub at: String,
    pub kind: String,
    pub data: Option<String>,
}

pub fn events(conn: &Connection, id: &str) -> anyhow::Result<Vec<JobEvent>> {
    let mut stmt = conn
        .prepare("SELECT seq, at, kind, data FROM job_events WHERE job_id = ?1 ORDER BY seq ASC")?;
    let rows = stmt.query_map(params![id], |row| {
        Ok(JobEvent {
            seq: row.get(0)?,
            at: row.get(1)?,
            kind: row.get(2)?,
            data: row.get(3)?,
        })
    })?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

#[derive(Clone, Debug, Default)]
pub struct JobFilter {
    pub unit: Option<String>,
    pub state: Option<JobState>,
    pub limit: usize,
}

pub fn list(conn: &Connection, filter: &JobFilter) -> anyhow::Result<Vec<Job>> {
    let limit = filter.limit.clamp(1, 200) as i64;
    let sql = format!(
        "SELECT {JOB_COLUMNS} FROM jobs
         WHERE (unit_id = ?1 OR ?1 IS NULL) AND (state = ?2 OR ?2 IS NULL)
         ORDER BY created_at DESC, id DESC LIMIT ?3"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(
        params![
            filter.unit.as_deref(),
            filter.state.map(|s| s.as_str()),
            limit
        ],
        read_job,
    )?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// 执行
// ---------------------------------------------------------------------------

/// 一次 Job 请求的描述。`client_key` 来自 `Idempotency-Key` 头；缺省时
/// 由 UUID 生成唯一触发，避免两次点击误判为同一个 Job。
#[derive(Clone, Debug)]
pub struct JobSpec<'a> {
    pub unit: &'a str,
    pub action: JobAction,
    pub generation: u64,
    pub trigger: &'a str,
    pub client_key: Option<&'a str>,
}

impl JobSpec<'_> {
    fn key(&self) -> String {
        let trigger = match self.client_column() {
            // The legacy key formatter folds pipes into slashes and drops controls.
            // Keep ordinary keys stable and separate lossy inputs before formatting.
            Some(raw) if raw.contains('|') || raw.chars().any(char::is_control) => {
                format!(
                    "client-escaped:{}",
                    raw.escape_default().to_string().replace('|', "\\x7c")
                )
            }
            Some(raw) => format!("client:{raw}"),
            None => format!("{}#{}", self.trigger, Uuid::new_v4()),
        };
        idempotency_key(self.action, self.unit, self.generation, &trigger)
    }

    fn client_column(&self) -> Option<&str> {
        self.client_key.map(str::trim).filter(|raw| !raw.is_empty())
    }

    fn previous_client_job(&self, conn: &Connection) -> anyhow::Result<Option<Job>> {
        let Some(client) = self.client_column() else {
            return Ok(None);
        };
        // Pre-Unit instance jobs used the raw instance ID as their unit_id.
        let legacy_unit = self.unit.strip_prefix("service:");
        // A client request is identified by unit, action and key, irrespective
        // of subsequent generation changes or its previous terminal state.
        let sql = format!(
            "SELECT {JOB_COLUMNS} FROM jobs
             WHERE (unit_id = ?1 OR unit_id = ?4) AND action = ?2 AND client_key = ?3
             ORDER BY rowid DESC LIMIT 1"
        );
        let job = conn
            .query_row(
                &sql,
                params![self.unit, self.action.as_str(), client, legacy_unit],
                read_job,
            )
            .optional()?;
        if let Some(job) = job {
            return Ok(Some(job));
        }
        // Older databases can contain folded keys whose original client value
        // cannot be backfilled. Compare their historical generation on retry.
        let sql = format!(
            "SELECT {JOB_COLUMNS} FROM jobs
             WHERE (unit_id = ?1 OR unit_id = ?3) AND action = ?2 AND client_key IS NULL
             ORDER BY rowid DESC"
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(
            params![self.unit, self.action.as_str(), legacy_unit],
            read_job,
        )?;
        let trigger = format!("client:{client}");
        for row in rows {
            let job = row?;
            if job.idempotency_key
                == idempotency_key(self.action, &job.unit, job.generation, &trigger)
            {
                return Ok(Some(job));
            }
        }
        Ok(None)
    }
}

/// Replays an existing client request before waiting on a lifecycle lock. The
/// transaction in run_with_lifecycle repeats the lookup before inserting.
fn replay_existing<T: Serialize + DeserializeOwned>(
    state: &SharedState,
    unit: &str,
    action: JobAction,
    client_key: Option<&str>,
) -> anyhow::Result<Option<T>> {
    if !enabled() || client_key.is_none_or(|key| key.trim().is_empty()) {
        return Ok(None);
    }
    let spec = JobSpec {
        unit,
        action,
        generation: 0,
        trigger: "",
        client_key,
    };
    let conn = state.db.try_conn()?;
    match spec.previous_client_job(&conn)? {
        Some(job) => replay(Some(job), &spec.key()).map(Some),
        None => Ok(None),
    }
}

/// 执行一次操作并记录 Job。`T` 必须可序列化（落库）且可反序列化
/// （幂等重放）。
///
/// B-06：watchdog 负责 deadline → `TimedOut` 与运行中取消。
pub async fn run<T, F, Fut>(state: &SharedState, spec: JobSpec<'_>, op: F) -> anyhow::Result<T>
where
    T: Serialize + DeserializeOwned + Send + 'static,
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = anyhow::Result<T>> + Send + 'static,
{
    run_with_lifecycle(state, spec, op, None).await
}

tokio::task_local! {
    static JOB_INTERRUPTED: Arc<AtomicBool>;
}

/// Check before a new runtime side effect, including after Java preparation.
pub(crate) fn ensure_not_interrupted() -> anyhow::Result<()> {
    anyhow::ensure!(
        !JOB_INTERRUPTED
            .try_with(|flag| flag.load(Ordering::Acquire))
            .unwrap_or(false),
        "job interrupted before runtime dispatch"
    );
    Ok(())
}

async fn run_with_lifecycle<T, F, Fut>(
    state: &SharedState,
    spec: JobSpec<'_>,
    op: F,
    lifecycle: Option<OwnedMutexGuard<()>>,
) -> anyhow::Result<T>
where
    T: Serialize + DeserializeOwned + Send + 'static,
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = anyhow::Result<T>> + Send + 'static,
{
    if !enabled() {
        return op().await;
    }

    let key = spec.key();
    let actor = Some(crate::util::current_actor("api"));
    let mut job = Job::new(
        Uuid::new_v4().to_string(),
        spec.unit,
        spec.action,
        spec.generation,
        key.clone(),
        actor,
    );
    let timeout = job_timeout();
    let deadline = job.created_at
        + chrono::Duration::from_std(timeout).unwrap_or_else(|_| chrono::Duration::seconds(1800));

    {
        let conn = state.db.try_conn().context("jobs: pool unavailable")?;
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        if let Some(existing) = spec.previous_client_job(&tx)? {
            return replay(Some(existing), &key);
        }
        if !insert_with_client(&tx, &job, spec.client_column())? {
            // A storage key alone is not proof of the same client request.
            if let Some(existing) = spec.previous_client_job(&tx)? {
                return replay(Some(existing), &key);
            }
            anyhow::bail!("job key conflicts with another request");
        }
        set_deadline(&tx, &job.id, deadline)?;
        job.start()?;
        write_transition(&tx, &job, JobState::Queued)?;
        tx.commit()?;
    }

    let job_id = job.id.clone();
    let unit = spec.unit.to_string();
    let action = spec.action;

    let interrupted = Arc::new(AtomicBool::new(false));
    let mut op_future = Box::pin(JOB_INTERRUPTED.scope(Arc::clone(&interrupted), op()));
    let outcome = tokio::select! {
        biased;
        result = &mut op_future => Outcome::Finished(result),
        interrupt = wait_interrupt(&job_id, deadline) => Outcome::Interrupted(interrupt),
    };
    let result = match outcome {
        Outcome::Interrupted(interrupt) => {
            interrupted.store(true, Ordering::Release);
            let err = finish_interrupted(state, &job_id, interrupt);
            if let Some(lifecycle) = lifecycle {
                // A runtime RPC may already be in flight. Let it settle before
                // stopping, while retaining this instance's lifecycle lock.
                schedule_cleanup(state, unit, action, job.generation, lifecycle, async move {
                    let _ = op_future.await;
                });
            }
            return Err(err);
        }
        Outcome::Finished(result) => result,
    };
    drop(op_future);
    let result = result.and_then(|value| {
        let raw = serde_json::to_string(&value)
            .context("operation completed but result could not be serialized")?;
        Ok((value, raw))
    });
    let result = match result {
        Ok((value, raw)) => {
            job.finish(JobState::Succeeded, Some(raw), None)?;
            Ok(value)
        }
        Err(err) => {
            job.finish(JobState::Failed, None, Some(err.to_string()))?;
            Err(err)
        }
    };
    let saved = (|| -> anyhow::Result<bool> {
        let conn = state.db.try_conn()?;
        let tx = conn.transaction()?;
        if !persist(&tx, &job, JobState::Running)? {
            let current = get(&tx, &job.id)?.context("job disappeared before finalisation")?;
            anyhow::ensure!(
                current.state == JobState::Cancelling,
                "job is already {}",
                current.state.as_str()
            );
            return Ok(false);
        }
        tx.commit()?;
        Ok(true)
    })()
    .with_context(|| match &result {
        Ok(_) => format!("job {job_id} completed but its result was not saved"),
        Err(err) => format!("job {job_id} failed ({err}) and its error was not saved"),
    });
    if !saved? {
        let err = finish_interrupted(state, &job_id, Interrupt::Cancelled);
        if let Some(lifecycle) = lifecycle {
            schedule_cleanup(
                state,
                unit,
                action,
                job.generation,
                lifecycle,
                std::future::ready(()),
            );
        }
        return Err(err);
    }
    result
}

enum Outcome<T> {
    Interrupted(Interrupt),
    Finished(anyhow::Result<T>),
}

#[derive(Clone, Copy)]
enum Interrupt {
    Cancelled,
    TimedOut,
}

/// 轮询取消标志 + deadline；每 500ms 检查一次，不阻塞事件循环。
async fn wait_interrupt(job_id: &str, deadline: DateTime<Utc>) -> Interrupt {
    loop {
        if cancel_requested(job_id) {
            return Interrupt::Cancelled;
        }
        let now = Utc::now();
        if now >= deadline {
            return Interrupt::TimedOut;
        }
        let remaining = (deadline - now)
            .to_std()
            .unwrap_or(Duration::from_millis(100));
        tokio::time::sleep(
            remaining
                .min(Duration::from_millis(500))
                .max(Duration::from_millis(50)),
        )
        .await;
    }
}

fn write_transition(
    tx: &crate::db_backend::Transaction<'_>,
    job: &Job,
    expected: JobState,
) -> anyhow::Result<()> {
    anyhow::ensure!(
        persist(tx, job, expected)?,
        "job {} changed concurrently",
        job.id
    );
    Ok(())
}

fn commit_transition(state: &SharedState, job: &Job, expected: JobState) -> anyhow::Result<()> {
    let conn = state.db.try_conn()?;
    let tx = conn.transaction()?;
    write_transition(&tx, job, expected)?;
    tx.commit()?;
    Ok(())
}

fn finish_interrupted(state: &SharedState, job_id: &str, interrupt: Interrupt) -> anyhow::Error {
    let result = persist_interrupt(state, job_id, interrupt);
    clear_cancel_flag(job_id);
    match result {
        Ok(detail) => anyhow::anyhow!("{detail} (job {job_id})"),
        Err(err) => err.context(format!(
            "job {job_id} interrupted but final state was not saved"
        )),
    }
}

fn persist_interrupt(
    state: &SharedState,
    job_id: &str,
    interrupt: Interrupt,
) -> anyhow::Result<&'static str> {
    let conn = state.db.try_conn()?;
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let mut job = get(&tx, job_id)?.context("job disappeared before finalisation")?;
    let previous = job.state;
    let (target, detail) = match (previous, interrupt) {
        (JobState::Cancelling, _) => (JobState::Cancelled, "cancelled by user"),
        (JobState::Running, Interrupt::TimedOut) => {
            (JobState::TimedOut, "job exceeded its deadline")
        }
        _ => anyhow::bail!("unexpected state {} for interrupted job", previous.as_str()),
    };
    job.finish(target, None, Some(detail.into()))?;
    write_transition(&tx, &job, previous)?;
    tx.commit()?;
    Ok(detail)
}

/// Best-effort cleanup while holding this unit's lifecycle lock.
async fn abort_runtime_locked(state: &SharedState, unit: &str, action: JobAction, generation: u64) {
    if crate::units::is_generic(unit) {
        crate::unit_driver::abort_after_timeout(state, unit, generation).await;
    } else if matches!(
        action,
        JobAction::Activate | JobAction::Restart | JobAction::Deactivate
    ) {
        let instance_id = instance_from_unit(unit);
        if let Err(err) = crate::instance::stop_instance_locked(state, instance_id).await {
            tracing::warn!(error = %err, %instance_id, "best-effort stop after job interrupt failed");
        }
    }
}

/// Transfer the lock to cleanup before returning an interruption to the caller.
fn schedule_cleanup(
    state: &SharedState,
    unit: String,
    action: JobAction,
    generation: u64,
    lifecycle: OwnedMutexGuard<()>,
    settle: impl std::future::Future<Output = ()> + Send + 'static,
) {
    let state = Arc::clone(state);
    let actor = crate::util::current_actor("api");
    tokio::spawn(crate::util::with_actor(actor, async move {
        let _lifecycle = lifecycle;
        settle.await;
        abort_runtime_locked(&state, &unit, action, generation).await;
    }));
}

fn replay<T>(existing: Option<Job>, key: &str) -> anyhow::Result<T>
where
    T: Serialize + DeserializeOwned,
{
    let Some(job) = existing else {
        anyhow::bail!("job row for idempotency key {key} disappeared");
    };
    match job.state {
        JobState::Succeeded => {
            let raw = job.result.as_deref().ok_or_else(|| {
                anyhow::anyhow!("job {} succeeded without a stored result", job.id)
            })?;
            serde_json::from_str(raw).context("jobs: decode stored result")
        }
        JobState::Failed | JobState::TimedOut | JobState::Cancelled | JobState::Superseded => {
            let detail = job.error.as_deref().unwrap_or("no detail");
            anyhow::bail!(
                "job {} already finished as {}: {detail}",
                job.id,
                job.state.as_str()
            )
        }
        JobState::Unknown => anyhow::bail!(
            "job {} is unknown after a restart; retry with a new Idempotency-Key",
            job.id
        ),
        _ => anyhow::bail!(
            "job {} is currently {}; wait for it or use a new Idempotency-Key",
            job.id,
            job.state.as_str()
        ),
    }
}

// ---------------------------------------------------------------------------
// 便捷包装
// ---------------------------------------------------------------------------

/// P2 起 Job 引用 `service:<instance>` Unit；P1 的历史行仍是裸实例 ID。
fn instance_unit(instance_id: &str) -> String {
    format!("service:{instance_id}")
}

fn instance_from_unit(unit: &str) -> &str {
    unit.strip_prefix("service:")
        .or_else(|| unit.strip_prefix("group:"))
        .unwrap_or(unit)
}

pub async fn unit_generation(state: &SharedState, id: &str) -> u64 {
    crate::instance::get_instance(state, id)
        .await
        .map(|view| view.generation)
        .unwrap_or(0)
}

pub async fn start_instance(
    state: &SharedState,
    id: &str,
    trigger: &str,
    client_key: Option<&str>,
) -> anyhow::Result<crate::instance::InstanceView> {
    run_instance_lifecycle(state, id, JobAction::Activate, trigger, client_key).await
}

pub async fn stop_instance(
    state: &SharedState,
    id: &str,
    trigger: &str,
    client_key: Option<&str>,
) -> anyhow::Result<crate::instance::InstanceView> {
    run_instance_lifecycle(state, id, JobAction::Deactivate, trigger, client_key).await
}

pub async fn restart_instance(
    state: &SharedState,
    id: &str,
    trigger: &str,
    client_key: Option<&str>,
) -> anyhow::Result<crate::instance::InstanceView> {
    run_instance_lifecycle(state, id, JobAction::Restart, trigger, client_key).await
}

async fn run_instance_lifecycle(
    state: &SharedState,
    id: &str,
    action: JobAction,
    trigger: &str,
    client_key: Option<&str>,
) -> anyhow::Result<crate::instance::InstanceView> {
    let unit = instance_unit(id);
    if let Some(value) = replay_existing(state, &unit, action, client_key)? {
        return Ok(value);
    }
    let lifecycle = state.lifecycle_lock(&unit).lock_owned().await;
    let state = Arc::clone(state);
    let id = id.to_string();
    let trigger = trigger.to_string();
    let client_key = client_key.map(str::to_string);
    let actor = crate::util::current_actor("api");
    // Keep the operation and cleanup alive if the HTTP request is disconnected.
    tokio::spawn(crate::util::with_actor(actor, async move {
        let generation = unit_generation(&state, &id).await;
        let op_state = Arc::clone(&state);
        run_with_lifecycle(
            &state,
            JobSpec {
                unit: &unit,
                action,
                generation,
                trigger: &trigger,
                client_key: client_key.as_deref(),
            },
            || async move {
                match action {
                    JobAction::Activate => {
                        crate::instance::start_instance_locked(&op_state, &id).await
                    }
                    JobAction::Deactivate => {
                        crate::instance::stop_instance_locked(&op_state, &id).await
                    }
                    JobAction::Restart => {
                        crate::instance::restart_instance_locked(&op_state, &id).await
                    }
                    _ => unreachable!("instance lifecycle action"),
                }
            },
            Some(lifecycle),
        )
        .await
    }))
    .await?
}

pub async fn create_backup(
    state: &SharedState,
    id: &str,
    trigger: &str,
    client_key: Option<&str>,
) -> anyhow::Result<crate::instance::BackupInfo> {
    let generation = unit_generation(state, id).await;
    let unit = instance_unit(id);
    let op_state = Arc::clone(state);
    let id = id.to_string();
    run(
        state,
        JobSpec {
            unit: &unit,
            action: JobAction::Backup,
            generation,
            trigger,
            client_key,
        },
        || async move { crate::instance::create_backup(&op_state, &id).await },
    )
    .await
}

// ---------------------------------------------------------------------------
// 取消与恢复
// ---------------------------------------------------------------------------

/// 取消 Job（B-06/B-07）。
///
/// - `queued/blocked/ready/leased/dispatched/unknown`：直接 `cancelled`；
/// - `running`：先 CAS 到 `cancelling` 并置内存取消标志，由 run() 的 watchdog
///   在操作返回/被丢弃后写 `cancelled`（HTTP 调用方可立即拿到 cancelling）；
/// - `cancelling`：幂等返回；终态返回错误。
pub fn cancel(state: &SharedState, id: &str) -> anyhow::Result<Job> {
    let conn = state.db.try_conn().context("jobs: pool unavailable")?;
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let mut job = get(&tx, id)?.context("job not found")?;
    let previous = job.state;
    if job.is_terminal() {
        anyhow::bail!("job {} is already {}", job.id, previous.as_str());
    }
    if previous == JobState::Cancelling {
        return Ok(job);
    }
    if previous == JobState::Running {
        job.request_cancel()?;
    } else {
        job.finish(JobState::Cancelled, None, Some("cancelled by user".into()))?;
    }
    write_transition(&tx, &job, previous)?;
    if job.state == JobState::Cancelling {
        let mut flags = CANCEL_FLAGS.lock().unwrap_or_else(|e| e.into_inner());
        tx.commit()?;
        flags.push(job.id.clone());
    } else {
        tx.commit()?;
    }
    Ok(job)
}

/// 控制面启动时调用：把重启前未完成的 Job 收敛掉。
///
/// - 尚未派发的（queued/blocked/ready/leased）→ `cancelled`；
/// - 已派发/执行中的 → `unknown`，再按实例观测状态尝试判定。
pub async fn recover(state: &SharedState) {
    let pending = match pending_jobs(state) {
        Ok(jobs) => jobs,
        Err(err) => {
            tracing::warn!(error = %err, "jobs: recovery scan failed");
            return;
        }
    };
    for mut job in pending {
        if let Err(err) = recover_job(state, &mut job).await {
            tracing::warn!(job = %job.id, error = %err, "job recovery failed");
        }
    }
}

fn pending_jobs(state: &SharedState) -> anyhow::Result<Vec<Job>> {
    let conn = state.db.try_conn()?;
    let sql = format!(
        "SELECT {JOB_COLUMNS} FROM jobs
         WHERE state IN ('queued','blocked','ready','leased','dispatched','running','cancelling','unknown')
         ORDER BY created_at ASC"
    );
    let mut stmt = conn.prepare(&sql)?;
    let mut jobs = Vec::new();
    for row in stmt.query_map([], read_job)? {
        match row {
            Ok(job) => jobs.push(job),
            Err(err) => tracing::warn!(error = %err, "cannot decode pending job"),
        }
    }
    Ok(jobs)
}

/// 把仍停留在 `unknown` 的 Job 按**当前**观测状态再收敛一次（由 reconcile 周期调用）。
///
/// `recover()` 只在控制面启动时执行一次；如果当时实例/Unit 还处于 `starting`/
/// `stopping` 等过渡态（例如远端节点尚未上报、init 暂时不可达），`resolve_unknown`
/// 会返回 `None` 并让 Job 永久停在 `unknown`。之后实例真正变成 running/stopped
/// 时，这里负责补做延迟收敛；仍无法判定的继续保持 unknown（可取消、不自动重放）。
pub async fn converge_unknown(state: &SharedState) {
    let jobs: Vec<Job> = {
        let Ok(conn) = state.db.try_conn() else {
            return;
        };
        let sql = format!(
            "SELECT {JOB_COLUMNS} FROM jobs WHERE state = 'unknown' ORDER BY created_at ASC"
        );
        let Ok(mut stmt) = conn.prepare(&sql) else {
            return;
        };
        let rows = stmt.query_map([], read_job);
        match rows {
            Ok(rows) => rows.filter_map(Result::ok).collect(),
            Err(err) => {
                tracing::warn!(error = %err, "jobs: unknown convergence scan failed");
                return;
            }
        }
    };
    for mut job in jobs {
        if let Err(err) = recover_job(state, &mut job).await {
            tracing::warn!(job = %job.id, error = %err, "job convergence failed");
        }
    }
}

async fn recover_job(state: &SharedState, job: &mut Job) -> anyhow::Result<()> {
    const INTERRUPTED_CANCEL: &str = "control restarted during cancellation";
    let previous = job.state;
    match previous {
        JobState::Unknown if job.error.as_deref() == Some(INTERRUPTED_CANCEL) => return Ok(()),
        JobState::Unknown => {}
        JobState::Cancelling => {
            job.finish(JobState::Unknown, None, Some(INTERRUPTED_CANCEL.into()))?;
            return commit_transition(state, job, previous);
        }
        JobState::Dispatched | JobState::Running => {
            job.finish(
                JobState::Unknown,
                None,
                Some("control restarted before job completion".into()),
            )?;
            commit_transition(state, job, previous)?;
        }
        _ => {
            job.finish(
                JobState::Cancelled,
                None,
                Some("control restarted before dispatch".into()),
            )?;
            return commit_transition(state, job, previous);
        }
    }
    if crate::units::is_generic(&job.unit) {
        let active = match job.action {
            JobAction::Activate => true,
            JobAction::Deactivate => false,
            _ => return Ok(()),
        };
        let conn = state.db.try_conn()?;
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let Some(unit) = crate::units::get(&tx, &job.unit)? else {
            return Ok(());
        };
        let Some(observed) = unit.state else {
            return Ok(());
        };
        let expected = if active {
            ("active", "running")
        } else {
            ("inactive", "dead")
        };
        let observed_at = observed
            .observed_at
            .as_deref()
            .map(DateTime::parse_from_rfc3339)
            .transpose()?;
        if unit.generation != job.generation
            || unit.desired != expected.0
            || observed.active_state != expected.0
            || observed.sub_state != expected.1
            || observed.last_error.is_some()
            || observed.healthy == Some(false)
            || !observed_at.is_some_and(|at| at >= job.started_at.unwrap_or(job.created_at))
        {
            return Ok(());
        }
        job.finish(JobState::Succeeded, Some(serde_json::to_string(&())?), None)?;
        write_transition(&tx, job, JobState::Unknown)?;
        tx.commit()?;
        return Ok(());
    }
    let active = match job.action {
        JobAction::Activate | JobAction::Restart => true,
        JobAction::Deactivate => false,
        _ => return Ok(()),
    };
    use crate::instance::InstanceStatus;
    let Some(view) = crate::instance::get_instance(state, instance_from_unit(&job.unit)).await
    else {
        return Ok(());
    };
    let expected = if active {
        InstanceStatus::Running
    } else {
        InstanceStatus::Stopped
    };
    let started_at = job.started_at.unwrap_or(job.created_at);
    let generation_matches = match job.action {
        JobAction::Activate => {
            view.generation == job.generation
                || (view.generation == job.generation.saturating_add(1)
                    && view.updated_at >= started_at)
        }
        JobAction::Deactivate => {
            view.generation == job.generation.saturating_add(1) && view.updated_at >= started_at
        }
        JobAction::Restart => {
            view.generation == job.generation.saturating_add(2) && view.updated_at >= started_at
        }
        _ => false,
    };
    if !generation_matches || view.desired_running != active || view.status != expected {
        return Ok(());
    }
    job.finish(
        JobState::Succeeded,
        Some(serde_json::to_string(&view)?),
        None,
    )?;
    commit_transition(state, job, JobState::Unknown)
}

// ---------------------------------------------------------------------------
// 测试
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::test_state;
    use serde_json::json;

    async fn state() -> (tempfile::TempDir, SharedState) {
        let tmp = tempfile::tempdir().unwrap();
        let state = test_state(&tmp.path().join("t.db")).await;
        (tmp, state)
    }

    #[tokio::test]
    async fn successful_run_is_journaled() {
        let (_tmp, state) = state().await;
        let value: serde_json::Value = run(
            &state,
            JobSpec {
                unit: "unit-a",
                action: JobAction::Backup,
                generation: 1,
                trigger: "test",
                client_key: Some("k-success"),
            },
            || async { Ok(json!({ "ok": true })) },
        )
        .await
        .unwrap();
        assert_eq!(value["ok"], true);

        let conn = state.db.try_conn().unwrap();
        let jobs = list(
            &conn,
            &JobFilter {
                unit: Some("unit-a".into()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].state, JobState::Succeeded);
        assert!(jobs[0].result.as_deref().unwrap().contains("\"ok\":true"));
        // B-06：Job 创建时写了 deadline_at。
        assert!(deadline_of(&conn, &jobs[0].id).is_some());
        let ev = events(&conn, &jobs[0].id).unwrap();
        assert_eq!(
            ev.iter().map(|e| e.kind.as_str()).collect::<Vec<_>>(),
            vec!["running", "succeeded"]
        );
    }

    #[tokio::test]
    async fn idempotent_replay_does_not_execute_twice() {
        let (_tmp, state) = state().await;
        let runs = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let key = Some("same-key");

        for generation in [2, 9] {
            let runs = runs.clone();
            let value: serde_json::Value = run(
                &state,
                JobSpec {
                    unit: "unit-b",
                    action: JobAction::Backup,
                    generation,
                    trigger: "test",
                    client_key: key,
                },
                || async move {
                    runs.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    Ok(json!({ "n": 1 }))
                },
            )
            .await
            .unwrap();
            assert_eq!(value["n"], 1);
        }
        assert_eq!(runs.load(std::sync::atomic::Ordering::SeqCst), 1);

        let conn = state.db.try_conn().unwrap();
        let jobs = list(
            &conn,
            &JobFilter {
                unit: Some("unit-b".into()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(jobs.len(), 1);
    }

    #[tokio::test]
    async fn distinct_client_keys_do_not_replay_each_others_backups() {
        let (_tmp, state) = state().await;
        let mut runs = 0;
        for (generation, key) in [(4, "a|b"), (4, "a/b"), (4, "a/b"), (5, "a|b")] {
            let value = run(
                &state,
                JobSpec {
                    unit: "service:backup",
                    action: JobAction::Backup,
                    generation,
                    trigger: "test",
                    client_key: Some(key),
                },
                || {
                    runs += 1;
                    async move { Ok(key.to_owned()) }
                },
            )
            .await
            .unwrap();
            assert_eq!(value, key);
        }
        assert_eq!(runs, 2);
    }

    #[tokio::test]
    async fn legacy_folded_client_key_replays_after_generation_changes() {
        let (_tmp, state) = state().await;
        let client = "x".repeat(400);
        let unit = "service:legacy-backup";
        let legacy_unit = "legacy-backup";
        let mut job = Job::new(
            "old-folded-key",
            legacy_unit,
            JobAction::Backup,
            1,
            idempotency_key(
                JobAction::Backup,
                legacy_unit,
                1,
                &format!("client:{client}"),
            ),
            None,
        );
        job.start().unwrap();
        job.finish(JobState::Succeeded, Some("42".into()), None)
            .unwrap();
        {
            let conn = state.db.try_conn().unwrap();
            insert(&conn, &job).unwrap();
        }
        let result: u64 = run(
            &state,
            JobSpec {
                unit,
                action: JobAction::Backup,
                generation: 8,
                trigger: "test",
                client_key: Some(&client),
            },
            || async { panic!("replayed job must not dispatch") },
        )
        .await
        .unwrap();
        assert_eq!(result, 42);
    }

    #[tokio::test]
    async fn unknown_client_key_cannot_be_reused_after_generation_changes() {
        let (_tmp, state) = state().await;
        let unit = "service:unknown-retry";
        let mut job = Job::new(
            "unknown-client-job",
            unit,
            JobAction::Activate,
            1,
            idempotency_key(JobAction::Activate, unit, 1, "client:unknown"),
            None,
        );
        job.start().unwrap();
        job.finish(JobState::Unknown, None, None).unwrap();
        {
            let conn = state.db.try_conn().unwrap();
            insert_with_client(&conn, &job, Some("unknown")).unwrap();
        }
        let error = run::<(), _, _>(
            &state,
            JobSpec {
                unit,
                action: JobAction::Activate,
                generation: 3,
                trigger: "test",
                client_key: Some("unknown"),
            },
            || async { panic!("unknown job must not dispatch again") },
        )
        .await
        .unwrap_err();
        assert!(
            error
                .to_string()
                .contains("retry with a new Idempotency-Key")
        );
    }

    #[tokio::test]
    async fn failure_is_recorded() {
        let (_tmp, state) = state().await;
        let err = run::<(), _, _>(
            &state,
            JobSpec {
                unit: "unit-c",
                action: JobAction::Activate,
                generation: 3,
                trigger: "test",
                client_key: Some("k-fail"),
            },
            || async { anyhow::bail!("boom") },
        )
        .await
        .unwrap_err();
        assert!(err.to_string().contains("boom"));

        let conn = state.db.try_conn().unwrap();
        let job = by_key(
            &conn,
            &idempotency_key(JobAction::Activate, "unit-c", 3, "client:k-fail"),
        )
        .unwrap()
        .expect("job row");
        assert_eq!(job.state, JobState::Failed);
        assert!(job.error.as_deref().unwrap().contains("boom"));
        let ev = events(&conn, &job.id).unwrap();
        assert_eq!(ev.last().unwrap().kind, "failed");
    }

    #[tokio::test]
    async fn recovery_cancels_undispatched_and_unknowns_running() {
        let (_tmp, state) = state().await;
        {
            let conn = state.db.try_conn().unwrap();
            let queued = Job::new(
                "queued-1",
                "unit-d",
                JobAction::Activate,
                1,
                "activate:unit-d:1:left",
                None,
            );
            insert(&conn, &queued).unwrap();

            let mut running_job = Job::new(
                "running-1",
                "unit-d",
                JobAction::Activate,
                1,
                "activate:unit-d:1:right",
                None,
            );
            running_job.start().unwrap();
            insert(&conn, &running_job).unwrap();
        }

        recover(&state).await;

        let conn = state.db.try_conn().unwrap();
        let queued = get(&conn, "queued-1").unwrap().unwrap();
        assert_eq!(queued.state, JobState::Cancelled);
        let running = get(&conn, "running-1").unwrap().unwrap();
        assert_eq!(running.state, JobState::Unknown);
    }

    #[test]
    fn extracts_idempotency_header() {
        let mut headers = axum::http::HeaderMap::new();
        assert_eq!(client_key(&headers), None);
        headers.insert("idempotency-key", "abc-123".parse().unwrap());
        assert_eq!(client_key(&headers), Some("abc-123"));
        headers.insert("idempotency-key", "   ".parse().unwrap());
        assert_eq!(client_key(&headers), None);
    }

    #[tokio::test]
    async fn cancel_undispatched_running_and_unknown() {
        let (_tmp, state) = state().await;
        let conn = state.db.try_conn().unwrap();
        let queued = Job::new(
            "cancel-1",
            "unit-e",
            JobAction::Backup,
            1,
            "backup:unit-e:1:test",
            None,
        );
        insert(&conn, &queued).unwrap();

        // 运行中：CAS 到 cancelling + 置取消标志（B-06）。
        let mut running = Job::new(
            "cancel-2",
            "unit-e",
            JobAction::Backup,
            1,
            "backup:unit-e:1:other",
            None,
        );
        running.start().unwrap();
        insert(&conn, &running).unwrap();

        let mut unknown = Job::new(
            "cancel-3",
            "unit-e",
            JobAction::Backup,
            1,
            "backup:unit-e:1:unknown",
            None,
        );
        unknown.start().unwrap();
        unknown.finish(JobState::Unknown, None, None).unwrap();
        insert(&conn, &unknown).unwrap();
        drop(conn);

        let cancelled = cancel(&state, "cancel-1").unwrap();
        assert_eq!(cancelled.state, JobState::Cancelled);

        let cancelling = cancel(&state, "cancel-2").unwrap();
        assert_eq!(cancelling.state, JobState::Cancelling);
        assert!(cancel_requested("cancel-2"));
        // 幂等：再次取消仍返回 cancelling。
        assert_eq!(
            cancel(&state, "cancel-2").unwrap().state,
            JobState::Cancelling
        );

        // Unknown 允许取消（B-07）。
        assert_eq!(
            cancel(&state, "cancel-3").unwrap().state,
            JobState::Cancelled
        );

        // watchdog 收尾：running → cancelling → cancelled。
        let err = finish_interrupted(&state, "cancel-2", Interrupt::Cancelled);
        assert!(err.to_string().contains("cancelled"));
        assert!(!cancel_requested("cancel-2"));
        let conn = state.db.try_conn().unwrap();
        assert_eq!(
            get(&conn, "cancel-2").unwrap().unwrap().state,
            JobState::Cancelled
        );
        let events = events(&conn, "cancel-2").unwrap();
        assert!(events.iter().any(|event| event.kind == "cancelled"));
    }

    #[tokio::test]
    async fn timeout_marks_job_timed_out() {
        let (_tmp, state) = state().await;
        let mut running = Job::new(
            "timeout-1",
            "unit-e",
            JobAction::Backup,
            1,
            "backup:unit-e:1:timeout",
            None,
        );
        running.start().unwrap();
        {
            let conn = state.db.try_conn().unwrap();
            insert(&conn, &running).unwrap();
        }
        let err = finish_interrupted(&state, "timeout-1", Interrupt::TimedOut);
        assert!(err.to_string().contains("deadline"));
        let conn = state.db.try_conn().unwrap();
        let job = get(&conn, "timeout-1").unwrap().unwrap();
        assert_eq!(job.state, JobState::TimedOut);
        assert!(job.finished_at.is_some());
    }

    #[tokio::test]
    async fn instance_retry_replays_original_stop_after_generation_changes() {
        let (_tmp, state) = state().await;
        let (status, body) = crate::api::handlers::testutil::request(
            &state,
            "POST",
            "/api/v1/instances",
            None,
            Some(json!({"name": "JobReplay", "port": 26624})),
        )
        .await;
        assert_eq!(status, axum::http::StatusCode::CREATED);
        let id = body["id"].as_str().unwrap();
        let first = stop_instance(&state, id, "test", Some("stop-once"))
            .await
            .unwrap();
        let replayed = stop_instance(&state, id, "test", Some("stop-once"))
            .await
            .unwrap();
        assert_eq!(first.generation, replayed.generation);
        assert_eq!(first.updated_at, replayed.updated_at);
        {
            let mut instances = state.instances.write().await;
            let instance = instances.get_mut(id).unwrap();
            instance.generation += 1;
        }
        let next = stop_instance(&state, id, "test", Some("stop-once"))
            .await
            .unwrap();
        assert_eq!(next.generation, first.generation);
        assert_eq!(unit_generation(&state, id).await, first.generation + 1);

        let fresh = stop_instance(&state, id, "test", Some("stop-again"))
            .await
            .unwrap();
        assert_eq!(fresh.generation, first.generation + 2);
    }

    #[tokio::test]
    async fn client_key_replay_finds_job_independently_of_generation_distance() {
        let (_tmp, state) = state().await;
        let (status, body) = crate::api::handlers::testutil::request(
            &state,
            "POST",
            "/api/v1/instances",
            None,
            Some(json!({"name": "FarReplay", "port": 26634})),
        )
        .await;
        assert_eq!(status, axum::http::StatusCode::CREATED);
        let id = body["id"].as_str().unwrap();
        let unit = instance_unit(id);
        {
            let mut instances = state.instances.write().await;
            let instance = instances.get_mut(id).unwrap();
            instance.generation = 5;
            instance.status = crate::instance::InstanceStatus::Stopped;
            instance.updated_at = Utc::now();
        }
        let view = crate::instance::get_instance(&state, id).await.unwrap();
        let mut job = Job::new(
            "far-replay-job",
            &unit,
            JobAction::Deactivate,
            1,
            idempotency_key(JobAction::Deactivate, &unit, 1, "client:far-key"),
            None,
        );
        job.start().unwrap();
        job.finish(
            JobState::Succeeded,
            Some(serde_json::to_string(&view).unwrap()),
            None,
        )
        .unwrap();
        {
            let conn = state.db.try_conn().unwrap();
            insert_with_client(&conn, &job, Some("far-key")).unwrap();
        }
        let replayed = stop_instance(&state, id, "test", Some("far-key"))
            .await
            .unwrap();
        assert_eq!(replayed.generation, 5);
        assert_eq!(replayed.updated_at, view.updated_at);
        let conn = state.db.try_conn().unwrap();
        let jobs = list(
            &conn,
            &JobFilter {
                unit: Some(unit.clone()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(jobs.len(), 1);
    }

    #[tokio::test]
    async fn failed_event_rolls_back_job_transition() {
        let (_tmp, state) = state().await;
        let spec = JobSpec {
            unit: "unit-event",
            action: JobAction::Backup,
            generation: 1,
            trigger: "test",
            client_key: Some("event-error"),
        };
        let key = spec.key();
        {
            let conn = state.db.try_conn().unwrap();
            conn.execute_batch(
                "CREATE TRIGGER fail_event BEFORE INSERT ON job_events
                BEGIN SELECT RAISE(ABORT, 'event rejected'); END;",
            )
            .unwrap();
        }
        let failure = run::<(), _, _>(&state, spec.clone(), || async {
            panic!("operation dispatched")
        })
        .await
        .unwrap_err();
        assert!(format!("{failure:#}").contains("event rejected"));
        {
            let conn = state.db.try_conn().unwrap();
            assert!(by_key(&conn, &key).unwrap().is_none());
            conn.execute_batch(
                "DROP TRIGGER fail_event;
                CREATE TRIGGER fail_success BEFORE INSERT ON job_events WHEN NEW.kind = 'succeeded'
                BEGIN SELECT RAISE(ABORT, 'event rejected'); END;",
            )
            .unwrap();
        }
        let failure = run(&state, spec, || async { Ok(()) }).await.unwrap_err();
        assert!(failure.to_string().contains("result was not saved"));
        let conn = state.db.try_conn().unwrap();
        let job = by_key(&conn, &key).unwrap().unwrap();
        assert_eq!(job.state, JobState::Running);
        assert!(job.result.is_none());
        assert_eq!(events(&conn, &job.id).unwrap().len(), 1);
    }

    #[tokio::test]
    async fn cancellation_committed_before_completion_wins() {
        let (_tmp, state) = state().await;
        let spec = JobSpec {
            unit: "unit-race",
            action: JobAction::Backup,
            generation: 1,
            trigger: "test",
            client_key: Some("cancel-on-return"),
        };
        let key = spec.key();
        let op_state = Arc::clone(&state);
        let op_key = key.clone();
        let failure = run(&state, spec, || async move {
            let id = {
                let conn = op_state.db.try_conn()?;
                by_key(&conn, &op_key)?.unwrap().id
            };
            cancel(&op_state, &id)?;
            cancel(&op_state, &id)?;
            Ok(())
        })
        .await
        .unwrap_err();
        assert!(failure.to_string().contains("cancelled"));
        let conn = state.db.try_conn().unwrap();
        let job = by_key(&conn, &key).unwrap().unwrap();
        assert_eq!(job.state, JobState::Cancelled);
        assert!(!cancel_requested(&job.id));
        let history = events(&conn, &job.id).unwrap();
        assert_eq!(
            history
                .iter()
                .map(|event| event.kind.as_str())
                .collect::<Vec<_>>(),
            vec!["running", "cancelling", "cancelled"]
        );
    }

    #[tokio::test]
    async fn generic_unknown_job_converges_from_unit_state() {
        let (_tmp, state) = state().await;
        let spec = cocktail_unit::UnitSpec {
            kind: cocktail_unit::UnitKind::Service,
            driver: "process".into(),
            desired: cocktail_unit::DesiredState::Active,
            deps: Default::default(),
            placement: Default::default(),
            resources: Default::default(),
            restart: Default::default(),
            labels: Default::default(),
            driver_spec: json!({"command": "/bin/true"}),
        };
        let unit_id = {
            let conn = state.db.try_conn().unwrap();
            let unit = crate::units::create_generic(&conn, "unknown-test", &spec).unwrap();
            unit.id
        };

        let mut job = Job::new(
            "unknown-generic-1",
            &unit_id,
            JobAction::Activate,
            0,
            "activate:generic:unknown:1",
            None,
        );
        job.start().unwrap();
        job.finish(JobState::Unknown, None, None).unwrap();
        {
            let mut conn = state.db.try_conn().unwrap();
            insert(&conn, &job).unwrap();
            let mut restart = job.clone();
            restart.id = "unknown-restart".into();
            restart.idempotency_key = "unknown-restart".into();
            restart.action = JobAction::Restart;
            insert(&conn, &restart).unwrap();
            let mut stale = job.clone();
            stale.id = "unknown-stale".into();
            stale.idempotency_key = "unknown-stale".into();
            stale.generation = 9;
            insert(&conn, &stale).unwrap();
            let unit = crate::units::get(&conn, &unit_id).unwrap().unwrap();
            crate::units::set_observed(
                &mut conn,
                &unit,
                "active",
                "running",
                Some(true),
                None,
                None,
                None,
            )
            .unwrap();
        }

        recover(&state).await;
        recover(&state).await;

        let conn = state.db.try_conn().unwrap();
        let job = get(&conn, "unknown-generic-1").unwrap().unwrap();
        assert_eq!(job.state, JobState::Succeeded);
        assert_eq!(job.result.as_deref(), Some("null"));
        replay::<()>(Some(job), "test").unwrap();
        assert_eq!(events(&conn, "unknown-generic-1").unwrap().len(), 1);
        assert_eq!(
            get(&conn, "unknown-restart").unwrap().unwrap().state,
            JobState::Unknown
        );
        assert_eq!(
            get(&conn, "unknown-stale").unwrap().unwrap().state,
            JobState::Unknown
        );
        drop(conn);
        let desired = cocktail_unit::DesiredState::Inactive;
        let generation = generic_generation(&state, &unit_id, desired).unwrap();
        let mut conn = state.db.try_conn().unwrap();
        let mut unit = crate::units::get(&conn, &unit_id).unwrap().unwrap();
        let stale = unit.clone();
        crate::units::set_desired(&conn, &mut unit, desired).unwrap();
        crate::units::set_desired(&conn, &mut unit, desired).unwrap();
        assert_eq!(unit.generation, generation);
        assert_eq!(crate::units::generic_spec(&unit).unwrap().desired, desired);
        assert!(
            crate::units::set_observed(
                &mut conn,
                &stale,
                "active",
                "running",
                Some(true),
                None,
                None,
                None
            )
            .is_err()
        );
    }

    #[tokio::test]
    async fn instance_unknown_jobs_follow_generation_bumps() {
        let (_tmp, state) = state().await;
        let (status, body) = crate::api::handlers::testutil::request(
            &state,
            "POST",
            "/api/v1/instances",
            None,
            Some(json!({"name": "RecoverJob", "port": 26631})),
        )
        .await;
        assert_eq!(status, axum::http::StatusCode::CREATED);
        let instance_id = body["id"].as_str().unwrap();
        let source = crate::instance::get_instance(&state, instance_id)
            .await
            .unwrap();
        let mut activate = Job::new(
            "unknown-instance-activate",
            instance_unit(instance_id),
            JobAction::Activate,
            source.generation,
            "activate:instance:unknown",
            None,
        );
        activate.start().unwrap();
        activate
            .finish(
                JobState::Unknown,
                None,
                Some("control restarted before job completion".into()),
            )
            .unwrap();
        {
            let conn = state.db.try_conn().unwrap();
            insert(&conn, &activate).unwrap();
        }
        {
            let mut instances = state.instances.write().await;
            let instance = instances.get_mut(instance_id).unwrap();
            instance.spec.desired_running = true;
            instance.generation += 1;
            instance.status = crate::instance::InstanceStatus::Running;
            instance.updated_at = Utc::now();
        }
        recover(&state).await;
        let conn = state.db.try_conn().unwrap();
        let recovered = get(&conn, &activate.id).unwrap().unwrap();
        assert_eq!(recovered.state, JobState::Succeeded);
        let view: crate::instance::InstanceView =
            serde_json::from_str(recovered.result.as_deref().unwrap()).unwrap();
        assert_eq!(view.id, instance_id);
        assert_eq!(view.generation, source.generation + 1);
        assert!(view.status == crate::instance::InstanceStatus::Running);
        replay::<crate::instance::InstanceView>(Some(recovered), "test").unwrap();
        drop(conn);

        let mut deactivate = Job::new(
            "unknown-instance-deactivate",
            instance_unit(instance_id),
            JobAction::Deactivate,
            view.generation,
            "deactivate:instance:unknown",
            None,
        );
        deactivate.start().unwrap();
        deactivate
            .finish(
                JobState::Unknown,
                None,
                Some("control restarted before job completion".into()),
            )
            .unwrap();
        {
            let conn = state.db.try_conn().unwrap();
            insert(&conn, &deactivate).unwrap();
        }
        {
            let mut instances = state.instances.write().await;
            let instance = instances.get_mut(instance_id).unwrap();
            instance.spec.desired_running = false;
            instance.generation += 1;
            instance.status = crate::instance::InstanceStatus::Stopped;
            instance.updated_at = Utc::now();
        }
        recover(&state).await;
        let conn = state.db.try_conn().unwrap();
        let recovered = get(&conn, &deactivate.id).unwrap().unwrap();
        assert_eq!(recovered.state, JobState::Succeeded);
        let view: crate::instance::InstanceView =
            serde_json::from_str(recovered.result.as_deref().unwrap()).unwrap();
        assert_eq!(view.generation, source.generation + 2);
        drop(conn);

        let mut stale = Job::new(
            "unknown-instance-stale",
            instance_unit(instance_id),
            JobAction::Deactivate,
            view.generation,
            "deactivate:instance:stale",
            None,
        );
        stale.start().unwrap();
        stale
            .finish(
                JobState::Unknown,
                None,
                Some("control restarted before job completion".into()),
            )
            .unwrap();
        {
            let conn = state.db.try_conn().unwrap();
            insert(&conn, &stale).unwrap();
        }
        recover(&state).await;
        let conn = state.db.try_conn().unwrap();
        assert_eq!(
            get(&conn, &stale.id).unwrap().unwrap().state,
            JobState::Unknown
        );
    }

    #[tokio::test]
    async fn instance_restart_unknown_requires_completed_generation() {
        let (_tmp, state) = state().await;
        let (status, body) = crate::api::handlers::testutil::request(
            &state,
            "POST",
            "/api/v1/instances",
            None,
            Some(json!({"name": "RestartRecover", "port": 26632})),
        )
        .await;
        assert_eq!(status, axum::http::StatusCode::CREATED);
        let instance_id = body["id"].as_str().unwrap();
        let source = crate::instance::get_instance(&state, instance_id)
            .await
            .unwrap();
        let mut restart = Job::new(
            "unknown-instance-restart",
            instance_unit(instance_id),
            JobAction::Restart,
            source.generation,
            "restart:instance:unknown",
            None,
        );
        restart.start().unwrap();
        restart
            .finish(
                JobState::Unknown,
                None,
                Some("control restarted before job completion".into()),
            )
            .unwrap();
        {
            let conn = state.db.try_conn().unwrap();
            insert(&conn, &restart).unwrap();
        }
        {
            let mut instances = state.instances.write().await;
            let instance = instances.get_mut(instance_id).unwrap();
            instance.spec.desired_running = false;
            instance.generation = source.generation + 1;
            instance.status = crate::instance::InstanceStatus::Stopped;
            instance.updated_at = Utc::now();
        }
        recover(&state).await;
        {
            let conn = state.db.try_conn().unwrap();
            assert_eq!(
                get(&conn, &restart.id).unwrap().unwrap().state,
                JobState::Unknown
            );
        }
        {
            let mut instances = state.instances.write().await;
            let instance = instances.get_mut(instance_id).unwrap();
            instance.spec.desired_running = true;
            instance.generation = source.generation + 2;
            instance.status = crate::instance::InstanceStatus::Running;
            instance.updated_at = Utc::now();
        }
        recover(&state).await;
        let conn = state.db.try_conn().unwrap();
        let recovered = get(&conn, &restart.id).unwrap().unwrap();
        assert_eq!(recovered.state, JobState::Succeeded);
        let view: crate::instance::InstanceView =
            serde_json::from_str(recovered.result.as_deref().unwrap()).unwrap();
        assert_eq!(view.generation, source.generation + 2);
        replay::<crate::instance::InstanceView>(Some(recovered), "test").unwrap();
    }

    #[tokio::test]
    async fn interrupted_lifecycle_keeps_its_lock_without_blocking_backup_or_other_units() {
        let (_tmp, state) = state().await;
        let (status, body) = crate::api::handlers::testutil::request(
            &state,
            "POST",
            "/api/v1/instances",
            None,
            Some(json!({"name": "CleanupOwner", "port": 26633})),
        )
        .await;
        assert_eq!(status, axum::http::StatusCode::CREATED);
        let instance_id = body["id"].as_str().unwrap();
        let unit = instance_unit(instance_id);
        let source = crate::instance::get_instance(&state, instance_id)
            .await
            .unwrap();
        let generation = source.generation;
        let (entered, entered_rx) = tokio::sync::oneshot::channel();
        let (settled, settled_rx) = tokio::sync::oneshot::channel();
        let job_state = Arc::clone(&state);
        let job_unit = unit.clone();
        let task = tokio::spawn(async move {
            let lifecycle = job_state.lifecycle_lock(&job_unit).lock_owned().await;
            run_with_lifecycle(
                &job_state,
                JobSpec {
                    unit: &job_unit,
                    action: JobAction::Activate,
                    generation,
                    trigger: "test",
                    client_key: Some("interrupted"),
                },
                || async move {
                    entered.send(()).unwrap();
                    settled_rx.await.unwrap();
                    Ok(())
                },
                Some(lifecycle),
            )
            .await
        });
        entered_rx.await.unwrap();
        let job_id = {
            let conn = state.db.try_conn().unwrap();
            by_key(
                &conn,
                &idempotency_key(JobAction::Activate, &unit, generation, "client:interrupted"),
            )
            .unwrap()
            .unwrap()
            .id
        };
        cancel(&state, &job_id).unwrap();
        let error = tokio::time::timeout(Duration::from_secs(3), task)
            .await
            .unwrap()
            .unwrap()
            .unwrap_err();
        assert!(error.to_string().contains("cancelled"));
        assert!(state.lifecycle_lock(&unit).try_lock_owned().is_err());
        assert!(
            state
                .lifecycle_lock("unrelated-unit")
                .try_lock_owned()
                .is_ok()
        );

        // A backup Job can finish while lifecycle cleanup is waiting.
        run(
            &state,
            JobSpec {
                unit: &unit,
                action: JobAction::Backup,
                generation,
                trigger: "test",
                client_key: None,
            },
            || async { Ok(()) },
        )
        .await
        .unwrap();
        assert!(state.lifecycle_lock(&unit).try_lock_owned().is_err());
        settled.send(()).unwrap();
        let _lifecycle = tokio::time::timeout(
            Duration::from_secs(3),
            state.lifecycle_lock(&unit).lock_owned(),
        )
        .await
        .unwrap();
        let stopped = crate::instance::get_instance(&state, instance_id)
            .await
            .unwrap();
        assert_eq!(stopped.generation, source.generation + 1);
        assert!(stopped.status == crate::instance::InstanceStatus::Stopped);
    }

    /// B-07 回归：控制面重启收敛时实例仍处于过渡态（Starting），Job 会停在
    /// Unknown；等实例真正变成 Running 后，reconcile 周期里的 converge_unknown
    /// 必须把它补收敛为终态，而不是永久 Unknown。
    #[tokio::test]
    async fn unknown_activate_job_converges_after_instance_state_is_observable() {
        let (_tmp, state) = state().await;
        let id = "inst-converge";
        let mut inst = crate::instance::Instance::with_id(
            id.into(),
            crate::instance::InstanceSpec {
                name: id.into(),
                workdir: format!("data/instances/{id}"),
                command: None,
                args: Vec::new(),
                memory_mib: 1024,
                core: "vanilla".into(),
                port: 25599,
                auto_restart: false,
                eula_accepted: false,
                webhook_url: None,
                runtime: crate::instance::RuntimeKind::Process,
                docker_image: None,
                cpu_limit: None,
                tags: Vec::new(),
                group: None,
                node_id: "local".into(),
                desired_running: true,
                backup_keep: 7,
                backup_hour: None,
                java_major: None,
                mc_version: None,
            },
        );
        inst.status = crate::instance::InstanceStatus::Starting;
        state.instances.write().await.insert(id.into(), inst);

        let mut job = Job::new(
            "unknown-inst-1",
            "service:inst-converge",
            JobAction::Activate,
            1,
            "activate:inst-converge:1",
            None,
        );
        job.start().unwrap();
        job.finish(JobState::Unknown, None, None).unwrap();
        {
            let conn = state.db.try_conn().unwrap();
            insert(&conn, &job).unwrap();
        }

        // 过渡态无法判定：保持 unknown，不写终态。
        converge_unknown(&state).await;
        {
            let conn = state.db.try_conn().unwrap();
            let job = get(&conn, "unknown-inst-1").unwrap().unwrap();
            assert_eq!(job.state, JobState::Unknown);
        }

        // 实例真正启动成功后，下一轮收敛应给出 Succeeded。
        state.instances.write().await.get_mut(id).unwrap().status =
            crate::instance::InstanceStatus::Running;
        converge_unknown(&state).await;
        let conn = state.db.try_conn().unwrap();
        let job = get(&conn, "unknown-inst-1").unwrap().unwrap();
        assert_eq!(job.state, JobState::Succeeded);
    }
}

// ---------------------------------------------------------------------------
// P3a：通用 Unit 的 Job 包装
// ---------------------------------------------------------------------------

fn generic_generation(
    state: &SharedState,
    id: &str,
    desired: cocktail_unit::DesiredState,
) -> anyhow::Result<u64> {
    let conn = state.db.try_conn()?;
    let unit = crate::units::get(&conn, id)?.context("unit not found")?;
    Ok(crate::units::target_generation(&unit, desired))
}

pub async fn activate_generic_unit(
    state: &SharedState,
    id: &str,
    trigger: &str,
    client_key: Option<&str>,
) -> anyhow::Result<()> {
    run_generic_lifecycle(
        state,
        id,
        cocktail_unit::DesiredState::Active,
        trigger,
        client_key,
    )
    .await
}

pub async fn deactivate_generic_unit(
    state: &SharedState,
    id: &str,
    trigger: &str,
    client_key: Option<&str>,
) -> anyhow::Result<()> {
    run_generic_lifecycle(
        state,
        id,
        cocktail_unit::DesiredState::Inactive,
        trigger,
        client_key,
    )
    .await
}

async fn run_generic_lifecycle(
    state: &SharedState,
    id: &str,
    desired: cocktail_unit::DesiredState,
    trigger: &str,
    client_key: Option<&str>,
) -> anyhow::Result<()> {
    let action = match desired {
        cocktail_unit::DesiredState::Active => JobAction::Activate,
        cocktail_unit::DesiredState::Inactive => JobAction::Deactivate,
    };
    if let Some(value) = replay_existing(state, id, action, client_key)? {
        return Ok(value);
    }
    let lifecycle = state.lifecycle_lock(id).lock_owned().await;
    let state = Arc::clone(state);
    let id = id.to_string();
    let trigger = trigger.to_string();
    let client_key = client_key.map(str::to_string);
    let actor = crate::util::current_actor("api");
    tokio::spawn(crate::util::with_actor(actor, async move {
        let generation = generic_generation(&state, &id, desired)?;
        let op_state = Arc::clone(&state);
        let op_id = id.clone();
        run_with_lifecycle(
            &state,
            JobSpec {
                unit: &id,
                action,
                generation,
                trigger: &trigger,
                client_key: client_key.as_deref(),
            },
            || async move {
                crate::unit_driver::apply_desired_locked(
                    &op_state,
                    &op_id,
                    desired,
                    Some(generation),
                )
                .await
            },
            Some(lifecycle),
        )
        .await
    }))
    .await?
}
