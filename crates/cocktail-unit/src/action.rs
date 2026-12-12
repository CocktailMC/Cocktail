use serde::{Deserialize, Serialize};

/// 一次具体操作。刻意与 Unit 类型解耦：同一个 `Backup` 可以作用于
/// service / container / group，由执行层解释。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobAction {
    Activate,
    Deactivate,
    Restart,
    Backup,
    Restore,
    Prune,
    ApplyConfig,
    RunCommand,
    Place,
    Migrate,
    Probe,
}

impl JobAction {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Activate => "activate",
            Self::Deactivate => "deactivate",
            Self::Restart => "restart",
            Self::Backup => "backup",
            Self::Restore => "restore",
            Self::Prune => "prune",
            Self::ApplyConfig => "apply_config",
            Self::RunCommand => "run_command",
            Self::Place => "place",
            Self::Migrate => "migrate",
            Self::Probe => "probe",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        Some(match raw.trim().to_ascii_lowercase().as_str() {
            "activate" | "start" => Self::Activate,
            "deactivate" | "stop" => Self::Deactivate,
            "restart" => Self::Restart,
            "backup" => Self::Backup,
            "restore" => Self::Restore,
            "prune" => Self::Prune,
            "apply_config" | "applyconfig" | "configure" => Self::ApplyConfig,
            "run_command" | "runcommand" | "command" => Self::RunCommand,
            "place" => Self::Place,
            "migrate" => Self::Migrate,
            "probe" => Self::Probe,
            _ => return None,
        })
    }

    /// 是否为幂等动作。非幂等动作在 `Unknown` 状态下默认不自动重试。
    pub const fn is_idempotent(self) -> bool {
        !matches!(self, Self::RunCommand | Self::Restore)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_aliases() {
        assert_eq!(JobAction::parse("start"), Some(JobAction::Activate));
        assert_eq!(JobAction::parse("STOP"), Some(JobAction::Deactivate));
        assert_eq!(JobAction::parse("run-command"), None);
        assert_eq!(JobAction::parse("runcommand"), Some(JobAction::RunCommand));
    }

    #[test]
    fn serde_snake_case() {
        let raw = serde_json::to_string(&JobAction::ApplyConfig).unwrap();
        assert_eq!(raw, "\"apply_config\"");
        assert_eq!(
            serde_json::from_str::<JobAction>("\"run_command\"").unwrap(),
            JobAction::RunCommand
        );
    }
}
