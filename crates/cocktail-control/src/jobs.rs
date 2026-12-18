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

use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::Context;
use chrono::{DateTime, Utc};
use cocktail_unit::{Job, JobAction, JobState, idempotency_key};
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::{Serialize, de::DeserializeOwned};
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

fn mark_cancel_requested(job_id: &str) {
    let mut flags = CANCEL_FLAGS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if !flags.iter().any(|id| id == job_id) {
        flags.push(job_id.to_string());
    }
}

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
pub fn insert(conn: &Connection, job: &Job) -> anyhow::Result<bool> {
    let changed = conn.execute(
        "INSERT OR IGNORE INTO jobs (
            id, unit_id, action, generation, parent_id, replica, state, blocked_reason,
            priority, node_id, allocation_id, idempotency_key, attempts, max_attempts,
            created_at, started_at, finished_at, error, result, actor, actor_role
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15,
                   ?16, ?17, ?18, ?19, ?20, ?21)",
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
        ],
    )?;
    Ok(changed == 1)
}

pub fn by_key(conn: &Connection, key: &str) -> anyhow::Result<Option<Job>> {
    let sql = format!("SELECT {JOB_COLUMNS} FROM jobs WHERE idempotency_key = ?1");
    Ok(conn.query_row(&sql, params![key], read_job).optional()?)
}

pub fn get(conn: &Connection, id: &str) -> anyhow::Result<Option<Job>> {
    let sql = format!("SELECT {JOB_COLUMNS} FROM jobs WHERE id = ?1");
    Ok(conn.query_row(&sql, params![id], read_job).optional()?)
}

/// 按 `expected` 做乐观并发更新；返回 `false` 表示状态已被其他执行者推进。
pub fn persist(conn: &Connection, job: &Job, expected: JobState) -> anyhow::Result<bool> {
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
    Ok(changed == 1)
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct JobEvent {
    pub seq: i64,
    pub at: String,
    pub kind: String,
    pub data: Option<String>,
}

pub fn append_event(
    conn: &Connection,
    unit: &str,
    job: &Job,
    kind: &str,
    data: Option<&str>,
) -> anyhow::Result<()> {
    conn.execute(
        "INSERT INTO job_events (at, job_id, unit_id, kind, data) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![Utc::now().to_rfc3339(), &job.id, unit, kind, data],
    )?;
    Ok(())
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
         WHERE (?1 IS NULL OR unit_id = ?1) AND (?2 IS NULL OR state = ?2)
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
        let trigger = match self.client_key {
            Some(raw) => format!("client:{}", raw.trim()),
            None => format!("{}#{}", self.trigger, Uuid::new_v4()),
        };
        idempotency_key(self.action, self.unit, self.generation, &trigger)
    }
}

/// 执行一次操作并记录 Job。`T` 必须可序列化（落库）且可反序列化
/// （幂等重放）。
///
/// B-06：外层 watchdog 负责 deadline → `TimedOut` 与运行中取消；超时/取消
/// 时会丢弃 op future（HTTP 侧不再等待），并 best-effort 向 runtime 下发停止。
pub async fn run<T, F, Fut>(state: &SharedState, spec: JobSpec<'_>, op: F) -> anyhow::Result<T>
where
    T: Serialize + DeserializeOwned,
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = anyhow::Result<T>>,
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

    let inserted = {
        let conn = state.db.try_conn().context("jobs: pool unavailable")?;
        let inserted = insert(&conn, &job)?;
        if inserted {
            set_deadline(&conn, &job.id, deadline)?;
        }
        inserted
    };
    if !inserted {
        let existing = {
            let conn = state.db.try_conn().context("jobs: pool unavailable")?;
            by_key(&conn, &key)?
        };
        return replay(existing, &key);
    }

    let queued_state = job.state;
    job.start()?;
    {
        let conn = state.db.try_conn().context("jobs: pool unavailable")?;
        if !persist(&conn, &job, queued_state)? {
            anyhow::bail!("job {} was superseded before start", job.id);
        }
        append_event(&conn, spec.unit, &job, JobState::Running.as_str(), None)?;
    }

    let job_id = job.id.clone();
    let unit = spec.unit.to_string();
    let action = spec.action;

    let mut op_future = Box::pin(op());
    let outcome = tokio::select! {
        biased;
        // 优先采纳已完成的操作（避免边界上把成功误判为超时）；取消标志在
        // 操作完成后的分支里再检查一次。
        result = &mut op_future => Outcome::Finished(result),
        interrupt = wait_interrupt(&job_id, deadline) => Outcome::Interrupted(interrupt),
    };
    drop(op_future);

    match outcome {
        Outcome::Interrupted(interrupt) => {
            let err = finish_interrupted(state, &job_id, interrupt);
            abort_runtime(state, &unit, action);
            Err(err)
        }
        Outcome::Finished(Ok(value)) => {
            if cancel_requested(&job_id) {
                let err = finish_interrupted(state, &job_id, Interrupt::Cancelled);
                abort_runtime(state, &unit, action);
                return Err(err);
            }
            let raw = serde_json::to_string(&value).context("jobs: serialize result")?;
            let running = job.state;
            job.finish(JobState::Succeeded, Some(raw), None)?;
            finish_persist(state, &job, running, None);
            Ok(value)
        }
        Outcome::Finished(Err(err)) => {
            if cancel_requested(&job_id) {
                let cancelled = finish_interrupted(state, &job_id, Interrupt::Cancelled);
                abort_runtime(state, &unit, action);
                return Err(cancelled);
            }
            let message = err.to_string();
            let running = job.state;
            job.finish(JobState::Failed, None, Some(message.clone()))?;
            finish_persist(state, &job, running, Some(&message));
            Err(err)
        }
    }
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

fn load_job(state: &SharedState, id: &str) -> Option<Job> {
    let conn = state.db.try_conn().ok()?;
    get(&conn, id).ok().flatten()
}

/// 以 CAS 方式把 Job 推进到 `to`，并写 job_events。
fn transition_to(state: &SharedState, job: &mut Job, to: JobState, detail: Option<&str>) -> bool {
    let previous = job.state;
    if job.finish(to, None, detail.map(str::to_string)).is_err() {
        return false;
    }
    let Ok(conn) = state.db.try_conn() else {
        return false;
    };
    if !persist(&conn, job, previous).unwrap_or(false) {
        return false;
    }
    let _ = append_event(&conn, &job.unit, job, to.as_str(), detail);
    true
}

/// 把被 watchdog 打断的 Job 收敛为 TimedOut / Cancelled；返回给调用方的错误。
fn finish_interrupted(state: &SharedState, job_id: &str, interrupt: Interrupt) -> anyhow::Error {
    clear_cancel_flag(job_id);
    let Some(mut job) = load_job(state, job_id) else {
        return anyhow::anyhow!("job {job_id} disappeared before finalisation");
    };
    if job.state.is_terminal() {
        return anyhow::anyhow!("job {} is already {}", job_id, job.state.as_str());
    }
    let detail = match interrupt {
        Interrupt::Cancelled => "cancelled by user".to_string(),
        Interrupt::TimedOut => "job exceeded its deadline".to_string(),
    };
    let (first, terminal) = match (interrupt, job.state) {
        (Interrupt::Cancelled, _) => (JobState::Cancelling, JobState::Cancelled),
        (Interrupt::TimedOut, JobState::Cancelling) => {
            // 用户取消优先于超时，直接收敛为 cancelled。
            (JobState::Cancelled, JobState::Cancelled)
        }
        (Interrupt::TimedOut, _) => (JobState::TimedOut, JobState::TimedOut),
    };
    if job.state != first && job.state != terminal {
        if !transition_to(state, &mut job, first, Some(&detail)) {
            return anyhow::anyhow!(
                "job {job_id}: failed to persist {} (concurrent state change)",
                first.as_str()
            );
        }
    }
    if first != terminal {
        let _ = transition_to(state, &mut job, terminal, Some(&detail));
    }
    anyhow::anyhow!("{detail} (job {job_id})")
}

/// 超时/取消后 best-effort 停止 runtime 侧执行体；失败只记 warn。
fn abort_runtime(state: &SharedState, unit: &str, action: JobAction) {
    let state = Arc::clone(state);
    let unit = unit.to_string();
    tokio::spawn(async move {
        if crate::units::is_generic(&unit) {
            crate::unit_driver::abort_after_timeout(&state, &unit).await;
        } else if matches!(
            action,
            JobAction::Activate | JobAction::Restart | JobAction::Deactivate
        ) {
            let instance_id = instance_from_unit(&unit).to_string();
            if let Err(err) = crate::instance::stop_instance(&state, &instance_id).await {
                tracing::warn!(error = %err, %instance_id, "best-effort stop after job interrupt failed");
            }
        }
    });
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

fn finish_persist(state: &SharedState, job: &Job, expected: JobState, data: Option<&str>) {
    let result = (|| -> anyhow::Result<()> {
        let conn = state.db.try_conn().context("jobs: pool unavailable")?;
        if !persist(&conn, job, expected)? {
            tracing::warn!(job = %job.id, "job state changed before finish; skip overwrite");
            return Ok(());
        }
        append_event(&conn, &job.unit, job, job.state.as_str(), data)?;
        Ok(())
    })();
    if let Err(err) = result {
        tracing::warn!(error = %err, job = %job.id, "failed to persist job terminal state");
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
    let generation = unit_generation(state, id).await;
    let unit = instance_unit(id);
    run(
        state,
        JobSpec {
            unit: &unit,
            action: JobAction::Activate,
            generation,
            trigger,
            client_key,
        },
        || crate::instance::start_instance(state, id),
    )
    .await
}

pub async fn stop_instance(
    state: &SharedState,
    id: &str,
    trigger: &str,
    client_key: Option<&str>,
) -> anyhow::Result<crate::instance::InstanceView> {
    let generation = unit_generation(state, id).await;
    let unit = instance_unit(id);
    run(
        state,
        JobSpec {
            unit: &unit,
            action: JobAction::Deactivate,
            generation,
            trigger,
            client_key,
        },
        || crate::instance::stop_instance(state, id),
    )
    .await
}

pub async fn restart_instance(
    state: &SharedState,
    id: &str,
    trigger: &str,
    client_key: Option<&str>,
) -> anyhow::Result<crate::instance::InstanceView> {
    let generation = unit_generation(state, id).await;
    let unit = instance_unit(id);
    run(
        state,
        JobSpec {
            unit: &unit,
            action: JobAction::Restart,
            generation,
            trigger,
            client_key,
        },
        || crate::instance::restart_instance(state, id),
    )
    .await
}

pub async fn create_backup(
    state: &SharedState,
    id: &str,
    trigger: &str,
    client_key: Option<&str>,
) -> anyhow::Result<crate::instance::BackupInfo> {
    let generation = unit_generation(state, id).await;
    let unit = instance_unit(id);
    run(
        state,
        JobSpec {
            unit: &unit,
            action: JobAction::Backup,
            generation,
            trigger,
            client_key,
        },
        || crate::instance::create_backup(state, id),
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
    let mut job = get(&conn, id)?.ok_or_else(|| anyhow::anyhow!("job not found"))?;
    if job.is_terminal() {
        anyhow::bail!("job {} is already {}", job.id, job.state.as_str());
    }
    match job.state {
        JobState::Running => {
            let previous = job.state;
            job.finish(
                JobState::Cancelling,
                None,
                Some("cancellation requested".into()),
            )?;
            if !persist(&conn, &job, previous)? {
                anyhow::bail!("job {} changed concurrently", job.id);
            }
            append_event(
                &conn,
                &job.unit,
                &job,
                JobState::Cancelling.as_str(),
                Some("cancellation requested"),
            )?;
            mark_cancel_requested(&job.id);
            Ok(job)
        }
        JobState::Cancelling => {
            mark_cancel_requested(&job.id);
            Ok(job)
        }
        // 未派发/已派发但未执行/Unknown：可以直接落到 cancelled。
        _ => {
            let previous = job.state;
            job.finish(JobState::Cancelled, None, Some("cancelled by user".into()))?;
            if !persist(&conn, &job, previous)? {
                anyhow::bail!("job {} changed concurrently", job.id);
            }
            append_event(&conn, &job.unit, &job, JobState::Cancelled.as_str(), None)?;
            Ok(job)
        }
    }
}

/// 控制面启动时调用：把重启前未完成的 Job 收敛掉。
///
/// - 尚未派发的（queued/blocked/ready/leased）→ `cancelled`；
/// - 已派发/执行中的 → `unknown`，再按实例观测状态尝试判定。
pub async fn recover(state: &SharedState) {
    let pending = {
        let Ok(conn) = state.db.try_conn() else {
            tracing::warn!("jobs: recovery skipped, database pool unavailable");
            return;
        };
        let sql = format!(
            "SELECT {JOB_COLUMNS} FROM jobs
             WHERE state IN ('queued','blocked','ready','leased','dispatched','running','cancelling')
             ORDER BY created_at ASC"
        );
        let mut stmt = match conn.prepare(&sql) {
            Ok(stmt) => stmt,
            Err(err) => {
                tracing::warn!(error = %err, "jobs: recovery query failed");
                return;
            }
        };
        let rows = stmt.query_map([], read_job);
        match rows {
            Ok(rows) => rows.filter_map(Result::ok).collect::<Vec<_>>(),
            Err(err) => {
                tracing::warn!(error = %err, "jobs: recovery scan failed");
                return;
            }
        }
    };

    for mut job in pending {
        let previous = job.state;
        let (next, error) = match previous {
            JobState::Dispatched | JobState::Running | JobState::Cancelling => (
                JobState::Unknown,
                "control restarted before job completion".to_string(),
            ),
            _ => (
                JobState::Cancelled,
                "control restarted before dispatch".to_string(),
            ),
        };
        if job.finish(next, None, Some(error.clone())).is_err() {
            continue;
        }
        {
            let Ok(conn) = state.db.try_conn() else {
                continue;
            };
            if !persist(&conn, &job, previous).unwrap_or(false) {
                continue;
            }
            let _ = append_event(&conn, &job.unit, &job, next.as_str(), Some(&error));
        }
        if next == JobState::Unknown {
            resolve_unknown(state, job).await;
        }
    }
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
    for job in jobs {
        resolve_unknown(state, job).await;
    }
}

fn status_label(status: crate::instance::InstanceStatus) -> &'static str {
    use crate::instance::InstanceStatus;
    match status {
        InstanceStatus::Created => "created",
        InstanceStatus::Starting => "starting",
        InstanceStatus::Running => "running",
        InstanceStatus::Stopping => "stopping",
        InstanceStatus::Stopped => "stopped",
        InstanceStatus::Crashed => "crashed",
    }
}

async fn resolve_unknown(state: &SharedState, job: Job) {
    // B-07：通用 Unit（P3a）没有 instances 行，按 unit_state + desired 收敛。
    if crate::units::is_generic(&job.unit) {
        resolve_unknown_generic(state, job).await;
        return;
    }
    let instance_id = instance_from_unit(&job.unit).to_string();
    let Some(view) = crate::instance::get_instance(state, &instance_id).await else {
        return;
    };
    use crate::instance::InstanceStatus;
    let target = match job.action {
        JobAction::Activate | JobAction::Restart => match view.status {
            InstanceStatus::Running => Some(JobState::Succeeded),
            InstanceStatus::Created | InstanceStatus::Stopped | InstanceStatus::Crashed => {
                Some(JobState::Failed)
            }
            _ => None,
        },
        JobAction::Deactivate => match view.status {
            InstanceStatus::Stopped | InstanceStatus::Created | InstanceStatus::Crashed => {
                Some(JobState::Succeeded)
            }
            _ => None,
        },
        _ => None,
    };
    let Some(target) = target else {
        return;
    };
    let error = (target == JobState::Failed).then(|| {
        format!(
            "instance is {} after restart; activation did not complete",
            status_label(view.status)
        )
    });
    conclude_job(state, job, target, error).await;
}

async fn resolve_unknown_generic(state: &SharedState, job: Job) {
    let unit = {
        let Ok(conn) = state.db.try_conn() else {
            return;
        };
        crate::units::get(&conn, &job.unit).ok().flatten()
    };
    let Some(unit) = unit else {
        conclude_job(
            state,
            job,
            JobState::Failed,
            Some("unit no longer exists after control restart".to_string()),
        )
        .await;
        return;
    };
    let active = unit
        .state
        .as_ref()
        .map(|state| state.active_state.as_str())
        .unwrap_or("unknown");
    let target = match job.action {
        JobAction::Activate | JobAction::Restart => match active {
            "active" | "running" => Some(JobState::Succeeded),
            "inactive" | "failed" | "unknown" => Some(JobState::Failed),
            _ => None,
        },
        JobAction::Deactivate => match active {
            "inactive" | "dead" | "failed" | "unknown" => Some(JobState::Succeeded),
            "active" | "running" => Some(JobState::Failed),
            _ => None,
        },
        _ => None,
    };
    let Some(target) = target else {
        return;
    };
    let error = (target == JobState::Failed).then(|| {
        format!(
            "unit is {active} after control restart; {} did not complete",
            job.action.as_str()
        )
    });
    conclude_job(state, job, target, error).await;
}

/// 以 CAS 收敛 Unknown Job 到终态并写事件。
async fn conclude_job(state: &SharedState, mut job: Job, target: JobState, error: Option<String>) {
    let previous = job.state;
    if job.finish(target, None, error.clone()).is_err() {
        return;
    }
    let Ok(conn) = state.db.try_conn() else {
        return;
    };
    if !persist(&conn, &job, previous).unwrap_or(false) {
        return;
    }
    let _ = append_event(&conn, &job.unit, &job, target.as_str(), error.as_deref());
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

        for _ in 0..2 {
            let runs = runs.clone();
            let value: serde_json::Value = run(
                &state,
                JobSpec {
                    unit: "unit-b",
                    action: JobAction::Backup,
                    generation: 2,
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
            crate::units::set_observed(
                &conn,
                &unit.id,
                "active",
                "running",
                Some(true),
                None,
                None,
                None,
                None,
            )
            .unwrap();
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
            let conn = state.db.try_conn().unwrap();
            insert(&conn, &job).unwrap();
        }

        resolve_unknown(&state, job).await;

        let conn = state.db.try_conn().unwrap();
        let job = get(&conn, "unknown-generic-1").unwrap().unwrap();
        assert_eq!(job.state, JobState::Succeeded);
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

fn generic_generation(state: &SharedState, id: &str) -> u64 {
    state
        .db
        .try_conn()
        .ok()
        .and_then(|conn| crate::units::get(&conn, id).ok().flatten())
        .map(|unit| unit.generation)
        .unwrap_or(0)
}

pub async fn activate_generic_unit(
    state: &SharedState,
    id: &str,
    trigger: &str,
    client_key: Option<&str>,
) -> anyhow::Result<()> {
    let generation = generic_generation(state, id);
    run(
        state,
        JobSpec {
            unit: id,
            action: JobAction::Activate,
            generation,
            trigger,
            client_key,
        },
        || crate::unit_driver::activate(state, id),
    )
    .await
}

pub async fn deactivate_generic_unit(
    state: &SharedState,
    id: &str,
    trigger: &str,
    client_key: Option<&str>,
) -> anyhow::Result<()> {
    let generation = generic_generation(state, id);
    run(
        state,
        JobSpec {
            unit: id,
            action: JobAction::Deactivate,
            generation,
            trigger,
            client_key,
        },
        || crate::unit_driver::deactivate(state, id),
    )
    .await
}
