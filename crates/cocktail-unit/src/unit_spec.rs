//! 通用 Unit 契约。
//!
//! `kind` 描述生命周期类别，`driver` 描述行为实现，`driver_spec` 是 Driver
//! 私有 JSON。核心只解释 kind/desired/deps/placement/resources/restart，
//! 不解释 driver_spec。

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnitKind {
    Service,
    Container,
    Capture,
    Network,
    Timer,
    Group,
}

impl UnitKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Service => "service",
            Self::Container => "container",
            Self::Capture => "capture",
            Self::Network => "network",
            Self::Timer => "timer",
            Self::Group => "group",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        Some(match raw.trim().to_ascii_lowercase().as_str() {
            "service" => Self::Service,
            "container" => Self::Container,
            "capture" => Self::Capture,
            "network" => Self::Network,
            "timer" => Self::Timer,
            "group" => Self::Group,
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DesiredState {
    Active,
    Inactive,
}

impl DesiredState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Inactive => "inactive",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        Some(match raw.trim().to_ascii_lowercase().as_str() {
            "active" | "running" => Self::Active,
            "inactive" | "stopped" => Self::Inactive,
            _ => return None,
        })
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct UnitDeps {
    #[serde(default)]
    pub requires: Vec<String>,
    #[serde(default)]
    pub wants: Vec<String>,
    #[serde(default)]
    pub after: Vec<String>,
    #[serde(default)]
    pub conflicts: Vec<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct PlacementSpec {
    /// `None` = 交给 Allocator；P3a 只支持显式 node。
    #[serde(default)]
    pub node: Option<String>,
    #[serde(default)]
    pub labels: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ResourceSpec {
    #[serde(default)]
    pub cpu_millis: u64,
    #[serde(default)]
    pub mem_mib: u64,
    #[serde(default)]
    pub ports: Vec<u16>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RestartSpec {
    /// `never` | `on-failure` | `always`
    #[serde(default = "default_restart")]
    pub policy: String,
    #[serde(default = "default_attempts")]
    pub max_attempts: u32,
}

fn default_restart() -> String {
    "on-failure".into()
}

fn default_attempts() -> u32 {
    3
}

impl Default for RestartSpec {
    fn default() -> Self {
        Self {
            policy: default_restart(),
            max_attempts: default_attempts(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct UnitSpec {
    pub kind: UnitKind,
    pub driver: String,
    #[serde(default = "default_desired")]
    pub desired: DesiredState,
    #[serde(default)]
    pub deps: UnitDeps,
    #[serde(default)]
    pub placement: PlacementSpec,
    #[serde(default)]
    pub resources: ResourceSpec,
    #[serde(default)]
    pub restart: RestartSpec,
    #[serde(default)]
    pub labels: BTreeMap<String, String>,
    /// Driver 私有配置；由 Driver 的 schema 校验。
    #[serde(default)]
    pub driver_spec: Value,
}

fn default_desired() -> DesiredState {
    DesiredState::Inactive
}

impl UnitSpec {
    pub fn validate_core(&self) -> Result<(), String> {
        if self.driver.trim().is_empty() {
            return Err("driver is required".into());
        }
        if self.driver.len() > 64
            || !self
                .driver
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
        {
            return Err("driver must be lowercase ascii [a-z0-9_-], max 64 chars".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn kind_and_desired_roundtrip() {
        for kind in [
            UnitKind::Service,
            UnitKind::Container,
            UnitKind::Capture,
            UnitKind::Network,
            UnitKind::Timer,
            UnitKind::Group,
        ] {
            assert_eq!(UnitKind::parse(kind.as_str()), Some(kind));
        }
        assert_eq!(DesiredState::parse("running"), Some(DesiredState::Active));
        assert_eq!(DesiredState::parse("stopped"), Some(DesiredState::Inactive));
    }

    #[test]
    fn spec_roundtrip_with_driver_fields() {
        let spec = UnitSpec {
            kind: UnitKind::Service,
            driver: "process".into(),
            desired: DesiredState::Inactive,
            deps: UnitDeps::default(),
            placement: PlacementSpec::default(),
            resources: ResourceSpec {
                ports: vec![8080],
                ..Default::default()
            },
            restart: RestartSpec::default(),
            labels: BTreeMap::new(),
            driver_spec: json!({"command": "code-server", "args": ["--auth", "none"]}),
        };
        let raw = serde_json::to_string(&spec).unwrap();
        let back: UnitSpec = serde_json::from_str(&raw).unwrap();
        assert_eq!(back.kind, UnitKind::Service);
        assert_eq!(back.driver_spec["command"], "code-server");
    }

    #[test]
    fn driver_name_is_sanitized() {
        let mut spec = UnitSpec {
            kind: UnitKind::Service,
            driver: "code-server".into(),
            desired: DesiredState::Inactive,
            deps: UnitDeps::default(),
            placement: PlacementSpec::default(),
            resources: ResourceSpec::default(),
            restart: RestartSpec::default(),
            labels: BTreeMap::new(),
            driver_spec: Value::Null,
        };
        assert!(spec.validate_core().is_ok());
        spec.driver = "Code Server".into();
        assert!(spec.validate_core().is_err());
    }
}
