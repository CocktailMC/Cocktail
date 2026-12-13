use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::{JobAction, JobState};

/// 一次具体操作的持久化记录。`result` 存成功结果的 JSON 文本，
/// `error` 存失败原因；二者都由执行层决定内容。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Job {
    pub id: String,
    pub unit: String,
    pub action: JobAction,
    pub generation: u64,

    #[serde(default)]
    pub parent: Option<String>,
    #[serde(default)]
    pub replica: Option<u32>,
    pub state: JobState,
    #[serde(default)]
    pub blocked_reason: Option<String>,
    pub priority: u8,
    #[serde(default)]
    pub node: Option<String>,
    #[serde(default)]
    pub allocation: Option<String>,

    pub idempotency_key: String,
    pub attempts: u32,
    pub max_attempts: u32,

    pub created_at: DateTime<Utc>,
    #[serde(default)]
    pub started_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub finished_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub result: Option<String>,
    #[serde(default)]
    pub actor: Option<String>,
    #[serde(default)]
    pub actor_role: Option<String>,
}

impl Job {
    pub fn new(
        id: impl Into<String>,
        unit: impl Into<String>,
        action: JobAction,
        generation: u64,
        idempotency_key: impl Into<String>,
        actor: Option<String>,
    ) -> Self {
        Self {
            id: id.into(),
            unit: unit.into(),
            action,
            generation,
            parent: None,
            replica: None,
            state: JobState::Queued,
            blocked_reason: None,
            priority: 100,
            node: None,
            allocation: None,
            idempotency_key: idempotency_key.into(),
            attempts: 0,
            max_attempts: 3,
            created_at: Utc::now(),
            started_at: None,
            finished_at: None,
            error: None,
            result: None,
            actor,
            actor_role: None,
        }
    }

    pub fn is_terminal(&self) -> bool {
        self.state.is_terminal()
    }

    /// 标记开始执行。只允许从 `Queued`（P1 embedded 捷径）或 `Ready`
    /// 进入；状态校验失败时返回错误，由调用方决定是否放弃执行。
    pub fn start(&mut self) -> Result<(), crate::TransitionError> {
        if self.state == JobState::Running {
            return Ok(());
        }
        crate::ensure_transition(self.state, JobState::Running)?;
        self.state = JobState::Running;
        self.started_at = Some(Utc::now());
        self.attempts = self.attempts.saturating_add(1);
        Ok(())
    }

    pub fn request_cancel(&mut self) -> Result<(), crate::TransitionError> {
        crate::ensure_transition(self.state, JobState::Cancelling)?;
        if self.state != JobState::Cancelling {
            self.state = JobState::Cancelling;
            self.error = Some("cancellation requested".into());
        }
        Ok(())
    }

    /// 写入终态。`result` 与 `error` 互斥，调用方负责内容。
    pub fn finish(
        &mut self,
        state: JobState,
        result: Option<String>,
        error: Option<String>,
    ) -> Result<(), crate::TransitionError> {
        if !(state.is_terminal() || state == JobState::Unknown)
            || (state == JobState::Succeeded) != result.is_some()
            || (result.is_some() && error.is_some())
        {
            return Err(crate::TransitionError {
                from: self.state,
                to: state,
            });
        }
        if self.state == state {
            if self.result == result && self.error == error {
                return Ok(());
            }
            return Err(crate::TransitionError {
                from: self.state,
                to: state,
            });
        }
        crate::ensure_transition(self.state, state)?;
        self.state = state;
        self.result = result;
        self.error = error;
        // `Unknown` 不是终态：保留时间戳为空，便于恢复流程继续处理。
        self.finished_at = state.is_terminal().then(Utc::now);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job() -> Job {
        Job::new(
            "j1",
            "mc",
            JobAction::Activate,
            1,
            "activate:mc:1:test",
            None,
        )
    }

    #[test]
    fn start_sets_running_and_timestamp() {
        let mut job = job();
        job.start().unwrap();
        assert_eq!(job.state, JobState::Running);
        assert!(job.started_at.is_some());
        assert_eq!(job.attempts, 1);
    }

    #[test]
    fn finish_records_result() {
        let mut job = job();
        job.start().unwrap();
        job.finish(JobState::Succeeded, Some("{\"ok\":true}".into()), None)
            .unwrap();
        assert!(job.is_terminal());
        assert!(job.finished_at.is_some());
        assert!(job.error.is_none());
    }

    #[test]
    fn duplicate_transitions_preserve_first_write() {
        let mut job = job();
        job.start().unwrap();
        let started = job.started_at;
        job.start().unwrap();
        assert_eq!(job.started_at, started);
        assert_eq!(job.attempts, 1);
        job.finish(JobState::Succeeded, Some("null".into()), None)
            .unwrap();
        let finished = job.finished_at;
        job.finish(JobState::Succeeded, Some("null".into()), None)
            .unwrap();
        assert!(
            job.finish(JobState::Succeeded, Some("42".into()), None)
                .is_err()
        );
        assert_eq!(job.result.as_deref(), Some("null"));
        assert_eq!(job.finished_at, finished);
    }

    #[test]
    fn finish_checks_result_and_state_before_mutating() {
        let mut job = job();
        assert!(job.finish(JobState::Running, None, None).is_err());
        job.start().unwrap();
        assert!(job.finish(JobState::Succeeded, None, None).is_err());
        assert!(
            job.finish(JobState::Failed, Some("1".into()), None)
                .is_err()
        );
        assert!(
            job.finish(JobState::Succeeded, Some("1".into()), Some("x".into()))
                .is_err()
        );
        assert_eq!(job.state, JobState::Running);
        job.finish(JobState::Unknown, None, Some("lost".into()))
            .unwrap();
        assert!(job.finished_at.is_none());
        job.finish(JobState::Succeeded, Some("null".into()), None)
            .unwrap();
        assert!(job.error.is_none());
        assert!(job.finished_at.is_some());
    }

    #[test]
    fn cannot_finish_queued_job() {
        let mut job = job();
        assert!(job.finish(JobState::Succeeded, None, None).is_err());
    }

    #[test]
    fn cannot_restart_terminal() {
        let mut job = job();
        job.start().unwrap();
        job.finish(JobState::Failed, None, Some("boom".into()))
            .unwrap();
        assert!(job.start().is_err());
    }
}
