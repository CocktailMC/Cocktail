use crate::api::handlers::db_conn;
use crate::platform;
use crate::release_check::CocktailVersion;
use crate::state::SharedState;
use axum::Json;
use axum::extract::State;
use serde::Serialize;
use std::sync::OnceLock;

/// 把 Cargo/npm semver 版本（如 `26.4.8-AT-D-01` 或 `26.4.8-AT-D-01+B1842`）
/// 规范成 Cocktail 产品版本 `26Q4.08.AT-D.01`。build metadata 不出现在 version 字段。
pub(crate) fn product_version_from_semver(raw: &str) -> String {
    match CocktailVersion::parse(raw) {
        Some(version) => version.display_base(),
        None => raw.to_string(),
    }
}

/// `26.4.8-AT-D-01` → `26Q4`（年份+季度）。
pub(crate) fn release_from_semver(raw: &str) -> String {
    match CocktailVersion::parse(raw) {
        Some(version) => format!("{:02}Q{}", version.year, version.quarter),
        None => raw.split('+').next().unwrap_or(raw).to_string(),
    }
}

/// `/api/v1/health` 的 `version` 字段：产品版本，不含 build metadata。
fn version_string() -> &'static str {
    static V: OnceLock<String> = OnceLock::new();
    V.get_or_init(|| product_version_from_semver(env!("CARGO_PKG_VERSION")))
}

/// `/api/v1/health` 的 `release` 字段：`YYQn`。
fn release_string() -> &'static str {
    static R: OnceLock<String> = OnceLock::new();
    R.get_or_init(|| release_from_semver(env!("CARGO_PKG_VERSION")))
}

#[derive(Serialize)]
pub struct HealthResponse {
    pub name: &'static str,
    pub version: &'static str,
    pub release: &'static str,
    pub status: &'static str,
    pub auth_required: bool,
    pub setup_required: bool,
    pub database_kind: crate::db_backend::DatabaseKind,
    pub database_redundant: bool,
    pub database_endpoint: &'static str,
    pub panel_name: String,
    pub admin_username: Option<String>,
    pub os: String,
    pub arch: String,
    pub family: String,
    pub hostname: String,
    pub distro_id: String,
    pub distro_name: String,
    pub distro_version: String,
    pub kernel: String,
    pub wsl: bool,
    pub plugin_host: String,
    pub plugin_host_ok: bool,
    pub plugins: usize,
}

pub async fn health(State(state): State<SharedState>) -> Json<HealthResponse> {
    let p = platform::detect();
    let (setup_required, panel_name, admin_username, db_ok) = match db_conn(&state) {
        Ok(conn) => match (crate::db::panel(&conn), crate::db::superadmin(&conn)) {
            (Ok(panel), Ok(admin)) => (
                admin.is_none(),
                panel.panel_name,
                admin.map(|a| a.username),
                true,
            ),
            _ => (false, "Cocktail Manager".to_string(), None, false),
        },
        Err(_) => {
            tracing::warn!("health check: database pool unavailable");
            (false, "Cocktail Manager".to_string(), None, false)
        }
    };
    let (plugin_host_ok, plugins) = crate::plugin_bridge::health_snapshot(&state).await;
    Json(HealthResponse {
        name: "cocktail-control",
        version: version_string(),
        release: release_string(),
        status: if db_ok { "ok" } else { "degraded" },
        auth_required: !setup_required || state.env_api_token.is_some(),
        setup_required,
        database_kind: state.db.kind(),
        database_redundant: state.db.redundant(),
        database_endpoint: state.db.active_endpoint(),
        panel_name,
        admin_username,
        os: p.os,
        arch: p.arch,
        family: p.family,
        hostname: p.hostname,
        distro_id: p.distro_id,
        distro_name: p.distro_name,
        distro_version: p.distro_version,
        kernel: p.kernel,
        wsl: p.wsl,
        plugin_host: state.plugin_host.clone(),
        plugin_host_ok,
        plugins,
    })
}

#[cfg(test)]
mod tests {
    use super::super::testutil::{request, setup_and_login};
    use crate::state::test_state;
    use axum::http::StatusCode;

    #[test]
    fn semver_maps_to_canonical_product_version() {
        assert_eq!(
            super::product_version_from_semver("26.4.8-AT-D-01"),
            "26Q4.08.AT-D.01"
        );
        assert_eq!(
            super::product_version_from_semver("26.4.8-AT-D-01+B1842"),
            "26Q4.08.AT-D.01"
        );
        assert_eq!(
            super::product_version_from_semver("26.4.11-DP"),
            "26Q4.11.DP"
        );
        assert_eq!(
            super::product_version_from_semver("26.4.11-DP+B1842"),
            "26Q4.11.DP"
        );
        assert_eq!(super::release_from_semver("26.4.8-AT-D-01"), "26Q4");
        assert_eq!(super::release_from_semver("26.4.11-DP"), "26Q4");
    }

    #[test]
    fn worktree_version_is_first_at_release() {
        // 发布身份守卫：进入 AT 的首个版本，升级下一个版本时同步更新此断言。
        let raw = env!("CARGO_PKG_VERSION");
        assert_eq!(super::product_version_from_semver(raw), "26Q4.08.AT.01");
        assert_eq!(
            super::product_version_from_semver("26.4.8-AT-01+B47"),
            "26Q4.08.AT.01"
        );
        assert_eq!(super::release_from_semver(raw), "26Q4");
    }

    #[tokio::test]
    async fn health_reports_identity() {
        let tmp = tempfile::tempdir().unwrap();
        let state = test_state(&tmp.path().join("t.db")).await;
        let (status, v) = request(&state, "GET", "/api/v1/health", None, None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(v["name"], "cocktail-control");
        assert_eq!(v["version"], super::version_string());
        assert_eq!(v["release"], super::release_string());
        assert_eq!(v["status"], "ok");
        assert!(v["setup_required"].as_bool().unwrap());
    }

    #[tokio::test]
    async fn health_after_setup_requires_auth() {
        let tmp = tempfile::tempdir().unwrap();
        let state = test_state(&tmp.path().join("t.db")).await;
        let _token = setup_and_login(&state).await;
        let (_, v) = request(&state, "GET", "/api/v1/health", None, None).await;
        assert_eq!(v["setup_required"], false);
        assert_eq!(v["auth_required"], true);
    }
}
