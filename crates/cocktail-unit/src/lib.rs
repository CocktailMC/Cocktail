//! Cocktail System：Unit / Job 的纯逻辑层。
//!
//! 这个 crate **不做 IO、不依赖 tokio/axum/rusqlite**，只包含：
//!
//! - [`Job`] 与 [`JobAction`]：一次具体操作；
//! - [`JobState`] 状态机与合法迁移校验；
//! - [`graph`]：依赖/顺序图的拓扑分层与环检测；
//! - [`idempotency_key`]：稳定、可落库的幂等键。
//!
//! 持久化与执行在 `cocktail-control` 的 `jobs` 模块中完成。验收标准见
//! `.trae/documents/cocktail-system-rfc.md` 的 P1。

mod action;
mod graph;
mod job;
mod key;
mod state;
mod unit_spec;

pub use action::JobAction;
pub use graph::{DepKind, Edge, GraphError, topological_layers};
pub use job::Job;
pub use key::{MAX_KEY_LEN, idempotency_key};
pub use state::{JobState, TransitionError, ensure_transition, transition_allowed};
pub use unit_spec::{
    DesiredState, PlacementSpec, ResourceSpec, RestartSpec, UnitDeps, UnitKind, UnitSpec,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn action_roundtrip() {
        for action in [
            JobAction::Activate,
            JobAction::Deactivate,
            JobAction::Restart,
            JobAction::Backup,
            JobAction::Restore,
            JobAction::Prune,
            JobAction::ApplyConfig,
            JobAction::RunCommand,
            JobAction::Place,
            JobAction::Migrate,
            JobAction::Probe,
        ] {
            assert_eq!(JobAction::parse(action.as_str()), Some(action));
        }
        assert_eq!(JobAction::parse("nope"), None);
    }

    #[test]
    fn idempotent_actions() {
        assert!(JobAction::Activate.is_idempotent());
        assert!(JobAction::Backup.is_idempotent());
        assert!(!JobAction::RunCommand.is_idempotent());
        assert!(!JobAction::Restore.is_idempotent());
    }

    #[test]
    fn job_starts_queued() {
        let job = Job::new(
            "job-1",
            "mc-survival",
            JobAction::Activate,
            7,
            "activate:mc-survival:7:api",
            Some("root".into()),
        );
        assert_eq!(job.state, JobState::Queued);
        assert_eq!(job.generation, 7);
        assert_eq!(job.max_attempts, 3);
        assert!(job.started_at.is_none());
    }
}
