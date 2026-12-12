use std::fmt;

use serde::{Deserialize, Serialize};

/// Job 生命周期。
///
/// P1 的 embedded 执行器会把 `Queued` 直接推进到 `Running`（跳过
/// Ready/Leased/Dispatched），这条捷径在表里显式允许；未来接入
/// Scheduler/Allocator 后走完整路径。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobState {
    Queued,
    Blocked,
    Ready,
    Leased,
    Dispatched,
    Running,
    Cancelling,
    Succeeded,
    Failed,
    TimedOut,
    Cancelled,
    Unknown,
    Superseded,
}

impl JobState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Blocked => "blocked",
            Self::Ready => "ready",
            Self::Leased => "leased",
            Self::Dispatched => "dispatched",
            Self::Running => "running",
            Self::Cancelling => "cancelling",
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
            Self::TimedOut => "timed_out",
            Self::Cancelled => "cancelled",
            Self::Unknown => "unknown",
            Self::Superseded => "superseded",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        Some(match raw.trim().to_ascii_lowercase().as_str() {
            "queued" => Self::Queued,
            "blocked" => Self::Blocked,
            "ready" => Self::Ready,
            "leased" => Self::Leased,
            "dispatched" => Self::Dispatched,
            "running" => Self::Running,
            "cancelling" | "canceling" => Self::Cancelling,
            "succeeded" => Self::Succeeded,
            "failed" => Self::Failed,
            "timed_out" | "timedout" => Self::TimedOut,
            "cancelled" | "canceled" => Self::Cancelled,
            "unknown" => Self::Unknown,
            "superseded" => Self::Superseded,
            _ => return None,
        })
    }

    pub const fn is_terminal(self) -> bool {
        matches!(
            self,
            Self::Succeeded | Self::Failed | Self::TimedOut | Self::Cancelled | Self::Superseded
        )
    }

    /// 非终态，仍在调度/执行链路上。
    pub const fn is_active(self) -> bool {
        !self.is_terminal()
    }
}

/// 合法迁移。`from == to` 视为幂等更新，永远允许。
pub const fn transition_allowed(from: JobState, to: JobState) -> bool {
    use JobState::*;
    if matches!(from, Succeeded | Failed | TimedOut | Cancelled | Superseded) {
        return false;
    }
    matches!(
        (from, to),
        (Queued, Ready | Running | Blocked | Cancelled | Superseded)
            | (Blocked, Ready | Cancelled | Superseded)
            | (Ready, Leased | Running | Cancelled | Superseded)
            | (Leased, Dispatched | Cancelled | Superseded)
            | (Dispatched, Running | Cancelling | Unknown | Cancelled)
            | (
                Running,
                Succeeded | Failed | TimedOut | Cancelling | Unknown
            )
            | (Cancelling, Cancelled | Failed | Unknown)
            | (Unknown, Succeeded | Failed | Cancelled)
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TransitionError {
    pub from: JobState,
    pub to: JobState,
}

impl fmt::Display for TransitionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "illegal job transition: {} -> {}",
            self.from.as_str(),
            self.to.as_str()
        )
    }
}

impl std::error::Error for TransitionError {}

pub fn ensure_transition(from: JobState, to: JobState) -> Result<(), TransitionError> {
    if from == to || transition_allowed(from, to) {
        Ok(())
    } else {
        Err(TransitionError { from, to })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminal_states_have_no_exit() {
        for terminal in [
            JobState::Succeeded,
            JobState::Failed,
            JobState::TimedOut,
            JobState::Cancelled,
            JobState::Superseded,
        ] {
            assert!(terminal.is_terminal());
            for next in [
                JobState::Queued,
                JobState::Running,
                JobState::Succeeded,
                JobState::Unknown,
            ] {
                assert!(!transition_allowed(terminal, next));
            }
        }
    }

    #[test]
    fn happy_path() {
        let path = [
            JobState::Queued,
            JobState::Ready,
            JobState::Leased,
            JobState::Dispatched,
            JobState::Running,
            JobState::Succeeded,
        ];
        for pair in path.windows(2) {
            assert_eq!(ensure_transition(pair[0], pair[1]), Ok(()));
        }
    }

    #[test]
    fn embedded_shortcut() {
        assert!(transition_allowed(JobState::Queued, JobState::Running));
    }

    #[test]
    fn unknown_can_resolve() {
        assert!(transition_allowed(JobState::Unknown, JobState::Succeeded));
        assert!(transition_allowed(JobState::Unknown, JobState::Failed));
        assert!(!transition_allowed(JobState::Unknown, JobState::Running));
    }

    #[test]
    fn illegal_jump_rejected() {
        let err = ensure_transition(JobState::Queued, JobState::Succeeded).unwrap_err();
        assert_eq!(err.from, JobState::Queued);
        assert_eq!(err.to, JobState::Succeeded);
        assert!(err.to_string().contains("queued -> succeeded"));
    }

    #[test]
    fn parse_roundtrip() {
        for state in [
            JobState::Queued,
            JobState::Blocked,
            JobState::Ready,
            JobState::Leased,
            JobState::Dispatched,
            JobState::Running,
            JobState::Cancelling,
            JobState::Succeeded,
            JobState::Failed,
            JobState::TimedOut,
            JobState::Cancelled,
            JobState::Unknown,
            JobState::Superseded,
        ] {
            assert_eq!(JobState::parse(state.as_str()), Some(state));
        }
    }
}
