use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use std::collections::BTreeMap;

use cocktail_unit::{DesiredState, JobState, PlacementSpec, UnitKind, UnitSpec};
use serde::Deserialize;
use serde_json::Value;

use crate::api::handlers::{ApiError, ErrorBody, bad_request, current_admin, db_conn, not_found};
use crate::jobs;
use crate::state::SharedState;
use crate::unit_driver;
use crate::units;

#[derive(Debug, Deserialize)]
pub struct UnitQuery {
    pub kind: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct CreateUnitBody {
    pub name: String,
    #[serde(default)]
    pub kind: Option<String>,
    pub driver: String,
    #[serde(default)]
    pub desired: Option<String>,
    #[serde(default)]
    pub labels: BTreeMap<String, String>,
    #[serde(default)]
    pub node: Option<String>,
    #[serde(default)]
    pub spec: Value,
}

#[derive(Debug, Deserialize)]
pub struct UpdateUnitBody {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub desired: Option<String>,
    #[serde(default)]
    pub labels: Option<BTreeMap<String, String>>,
    #[serde(default)]
    pub node: Option<String>,
    #[serde(default)]
    pub spec: Option<Value>,
}

#[derive(Debug, Deserialize)]
pub struct JobQuery {
    pub unit: Option<String>,
    pub state: Option<String>,
    pub limit: Option<usize>,
}

#[derive(Debug, Deserialize)]
pub struct UnitLogQuery {
    #[serde(default)]
    pub tail: Option<usize>,
}

#[derive(Debug, Deserialize)]
pub struct DeleteUnitQuery {
    #[serde(default)]
    pub force: bool,
}

/// 审计里 params 只留摘要，避免把超长/敏感 payload 全量落盘。
fn summarize(value: &Value) -> String {
    let raw = value.to_string();
    if raw.chars().count() > 256 {
        format!("{}…", raw.chars().take(256).collect::<String>())
    } else {
        raw
    }
}

pub async fn list_jobs(
    State(state): State<SharedState>,
    Query(query): Query<JobQuery>,
) -> Result<impl IntoResponse, ApiError> {
    let state_filter = match query.state.as_deref() {
        None => None,
        Some(raw) => Some(
            JobState::parse(raw).ok_or_else(|| bad_request(format!("unknown job state: {raw}")))?,
        ),
    };
    let conn = db_conn(&state)?;
    let filter = jobs::JobFilter {
        unit: query.unit,
        state: state_filter,
        limit: query.limit.unwrap_or(50),
    };
    let rows = jobs::list(&conn, &filter).map_err(|err| bad_request(err.to_string()))?;
    // `Job` 结构里没有 deadline 字段（cocktail-unit 不在本区写作用域），
    // 这里补一个只读 deadline_at 供前端展示。
    let mut out = Vec::with_capacity(rows.len());
    for job in &rows {
        let mut value = serde_json::to_value(job).map_err(|err| bad_request(err.to_string()))?;
        if let Some(object) = value.as_object_mut() {
            object.insert(
                "deadline_at".into(),
                jobs::deadline_of(&conn, &job.id)
                    .map(Value::String)
                    .unwrap_or(Value::Null),
            );
        }
        out.push(value);
    }
    Ok(Json(out))
}

pub async fn get_job(
    State(state): State<SharedState>,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    let conn = db_conn(&state)?;
    let job = jobs::get(&conn, &id)
        .map_err(|err| bad_request(err.to_string()))?
        .ok_or_else(|| not_found("job not found"))?;
    let events = jobs::events(&conn, &id).map_err(|err| bad_request(err.to_string()))?;
    let deadline = jobs::deadline_of(&conn, &id);
    Ok(Json(serde_json::json!({
        "job": job,
        "events": events,
        "deadline_at": deadline,
    })))
}

pub async fn cancel_job(
    State(state): State<SharedState>,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    match jobs::cancel(&state, &id) {
        Ok(job) => Ok(Json(job)),
        Err(err) if err.to_string().contains("not found") => Err(not_found(err.to_string())),
        Err(err) => Err((
            StatusCode::CONFLICT,
            Json(ErrorBody {
                error: err.to_string(),
            }),
        )),
    }
}

pub async fn list_units(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Query(query): Query<UnitQuery>,
) -> Result<impl IntoResponse, ApiError> {
    let can_settings = caller_can_settings(&state, &headers).await;
    let conn = db_conn(&state)?;
    let list =
        units::list(&conn, query.kind.as_deref()).map_err(|err| bad_request(err.to_string()))?;
    Ok(Json(
        list.into_iter()
            .map(|unit| redact_unit_secrets(unit, can_settings))
            .collect::<Vec<_>>(),
    ))
}
pub async fn get_unit(
    State(state): State<SharedState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Result<impl IntoResponse, ApiError> {
    unit_driver::refresh(&state, &id).await;
    let can_settings = caller_can_settings(&state, &headers).await;
    let conn = db_conn(&state)?;
    let unit = units::get(&conn, &id)
        .map_err(|err| bad_request(err.to_string()))?
        .ok_or_else(|| not_found("unit not found"))?;
    Ok(Json(redact_unit_secrets(unit, can_settings)))
}
async fn caller_can_settings(state: &SharedState, headers: &HeaderMap) -> bool {
    match current_admin(state, headers).await {
        Ok(admin) => crate::auth::can(&admin.role, "settings"),
        Err(_) => false,
    }
}
fn redact_unit_secrets(mut unit: units::UnitView, can_settings: bool) -> units::UnitView {
    if can_settings {
        return unit;
    }
    if let Some(driver) = unit
        .spec
        .get_mut("driver_spec")
        .and_then(Value::as_object_mut)
    {
        if let Some(env) = driver.get_mut("env").and_then(Value::as_object_mut) {
            for value in env.values_mut() {
                *value = Value::String("***".into());
            }
        }
    }
    unit
}
pub async fn list_unit_drivers() -> impl IntoResponse {
    Json(serde_json::json!([
        {
            "id": "process",
            "kinds": ["service"],
            "schema": crate::unit_driver::schema("process")
        },
        {
            "id": "container",
            "kinds": ["container"],
            "schema": crate::unit_driver::schema("container")
        }
    ]))
}

pub async fn list_unit_templates() -> impl IntoResponse {
    Json(serde_json::json!([
        {
            "id": "code-server",
            "name": "code-server",
            "kind": "service",
            "driver": "process",
            "description": "VS Code in the browser",
            "spec": {
                "command": "code-server",
                "args": ["--bind-addr", "127.0.0.1:8080", "--auth", "none"],
                "port": 8080
            }
        },
        {
            "id": "python-http",
            "name": "Python HTTP server",
            "kind": "service",
            "driver": "process",
            "description": "Static file server on 8000",
            "spec": {
                "command": "python3",
                "args": ["-m", "http.server", "8000", "--bind", "127.0.0.1"],
                "port": 8000
            }
        },
        {
            "id": "nginx-docker",
            "name": "nginx (Docker)",
            "kind": "container",
            "driver": "container",
            "description": "nginx:alpine on 8080 via Docker",
            "spec": {
                "image": "nginx:alpine",
                "engine": "docker",
                "port": 8080,
                "container_port": 80
            }
        },
        {
            "id": "nginx-podman",
            "name": "nginx (Podman)",
            "kind": "container",
            "driver": "container",
            "description": "nginx:alpine on 8081 via Podman",
            "spec": {
                "image": "nginx:alpine",
                "engine": "podman",
                "port": 8081,
                "container_port": 80
            }
        }
    ]))
}

pub async fn create_unit(
    State(state): State<SharedState>,
    headers: axum::http::HeaderMap,
    Json(body): Json<CreateUnitBody>,
) -> Result<impl IntoResponse, ApiError> {
    let name = body.name.trim();
    if name.is_empty() {
        return Err(bad_request("name is required"));
    }
    let kind = match body.kind.as_deref() {
        Some(raw) => {
            UnitKind::parse(raw).ok_or_else(|| bad_request(format!("unknown unit kind: {raw}")))?
        }
        None => UnitKind::Service,
    };
    let desired = match body.desired.as_deref() {
        Some(raw) => DesiredState::parse(raw)
            .ok_or_else(|| bad_request(format!("unknown desired state: {raw}")))?,
        None => DesiredState::Inactive,
    };
    let spec = UnitSpec {
        kind,
        driver: body.driver,
        desired,
        deps: Default::default(),
        placement: PlacementSpec {
            node: body.node,
            labels: BTreeMap::new(),
        },
        resources: Default::default(),
        restart: Default::default(),
        labels: body.labels,
        driver_spec: body.spec,
    };
    if let Err(err) = unit_driver::validate_spec(&spec) {
        return Err(bad_request(err.to_string()));
    }
    let unit = {
        let conn = db_conn(&state)?;
        units::create_generic(&conn, name, &spec).map_err(|err| bad_request(err.to_string()))?
    };
    let mut audit_spec = spec.driver_spec.clone();
    crate::util::redact_env_values(&mut audit_spec);
    crate::util::audit(
        "unit.create",
        Some(&unit.id),
        serde_json::json!({
            "unit_id": unit.id,
            "name": name,
            "kind": kind.as_str(),
            "driver": spec.driver,
            "desired": desired.as_str(),
            "driver_spec": audit_spec,
        }),
        "api",
    );
    // B-15：create 时 desired=active 要真正触发 activate，而不是只落库。
    if desired == DesiredState::Active {
        if let Err(err) =
            jobs::activate_generic_unit(&state, &unit.id, "api", jobs::client_key(&headers)).await
        {
            return Err((
                StatusCode::BAD_GATEWAY,
                Json(ErrorBody {
                    error: format!("unit {} created but activation failed: {err}", unit.id),
                }),
            ));
        }
        return Ok((
            StatusCode::CREATED,
            unit_after(&state, &unit.id, &headers).await?,
        ));
    }
    Ok((StatusCode::CREATED, Json(unit)))
}

pub async fn update_unit(
    State(state): State<SharedState>,
    Path(id): Path<String>,
    headers: axum::http::HeaderMap,
    Json(body): Json<UpdateUnitBody>,
) -> Result<impl IntoResponse, ApiError> {
    if !units::is_generic(&id) {
        return Err(bad_request("unit is managed by an adapter"));
    }
    let current = {
        let conn = db_conn(&state)?;
        units::get(&conn, &id)
            .map_err(|err| bad_request(err.to_string()))?
            .ok_or_else(|| not_found("unit not found"))?
    };
    let active = current.desired == "active"
        || current
            .state
            .as_ref()
            .is_some_and(|s| matches!(s.active_state.as_str(), "active" | "activating"));
    let spec_changed = body.spec.is_some();
    let node_changed = body.node.is_some();
    // 运行中的 Unit 不允许热改 spec/node；desired 变更允许（B-15）。
    if active && (spec_changed || node_changed) {
        return Err(bad_request("deactivate the unit before changing its spec"));
    }
    let previous_desired = current.desired.clone();
    let mut next = units::generic_spec(&current).map_err(|err| bad_request(err.to_string()))?;
    if let Some(spec) = body.spec {
        next.driver_spec = spec;
    }
    if let Some(desired) = body.desired.as_deref() {
        next.desired = DesiredState::parse(desired)
            .ok_or_else(|| bad_request(format!("unknown desired state: {desired}")))?;
    }
    if let Some(labels) = body.labels {
        next.labels = labels;
    }
    if let Some(node) = body.node {
        next.placement.node = Some(node);
    }
    if let Err(err) = unit_driver::validate_spec(&next) {
        return Err(bad_request(err.to_string()));
    }
    let name = body
        .name
        .as_deref()
        .map(str::trim)
        .filter(|n| !n.is_empty());
    let updated = {
        let conn = db_conn(&state)?;
        units::update_generic(&conn, &id, name, Some(&next), None)
            .map_err(|err| bad_request(err.to_string()))?
    };
    crate::util::audit(
        "unit.update",
        Some(&id),
        serde_json::json!({
            "unit_id": id,
            "desired": next.desired.as_str(),
            "spec_changed": spec_changed,
            "node_changed": node_changed,
        }),
        "api",
    );
    // B-15：desired 变化要真的触发 activate/deactivate（走 Job 记录）。
    if updated.desired != previous_desired {
        let result = if updated.desired == "active" {
            jobs::activate_generic_unit(&state, &id, "api", jobs::client_key(&headers)).await
        } else {
            jobs::deactivate_generic_unit(&state, &id, "api", jobs::client_key(&headers)).await
        };
        if let Err(err) = result {
            return Err((
                StatusCode::BAD_GATEWAY,
                Json(ErrorBody {
                    error: format!(
                        "unit {id} desired={} persisted but reconcile failed: {err}",
                        updated.desired
                    ),
                }),
            ));
        }
        unit_driver::refresh(&state, &id).await;
        return Ok(unit_after(&state, &id, &headers).await?);
    }
    Ok(Json(updated))
}

pub async fn delete_unit(
    State(state): State<SharedState>,
    Path(id): Path<String>,
    Query(query): Query<DeleteUnitQuery>,
) -> Result<impl IntoResponse, ApiError> {
    if !units::is_generic(&id) {
        return Err(bad_request("unit is managed by an adapter"));
    }
    {
        let conn = db_conn(&state)?;
        units::get(&conn, &id)
            .map_err(|err| bad_request(err.to_string()))?
            .ok_or_else(|| not_found("unit not found"))?;
    }
    // B-03：删除前总是尝试停一次；stop 失败不再吞掉——容器可能仍在占端口。
    // 只有显式 ?force=true 才允许删记录（强制删除需审计）。
    let stop_error = unit_driver::deactivate(&state, &id).await.err();
    if let Some(err) = &stop_error {
        crate::util::audit(
            "unit.delete.blocked",
            Some(&id),
            serde_json::json!({
                "unit_id": id,
                "error": err.to_string(),
                "force": query.force,
            }),
            "api",
        );
        if !query.force {
            return Err((
                StatusCode::BAD_GATEWAY,
                Json(ErrorBody {
                    error: format!(
                        "stop failed before delete: {err}; retry with ?force=true to delete the record anyway"
                    ),
                }),
            ));
        }
    }
    {
        let conn = db_conn(&state)?;
        units::delete_generic(&conn, &id).map_err(|err| bad_request(err.to_string()))?;
    }
    crate::util::audit(
        if query.force {
            "unit.delete.force"
        } else {
            "unit.delete"
        },
        Some(&id),
        serde_json::json!({
            "unit_id": id,
            "forced": query.force,
            "stop_error": stop_error.as_ref().map(|err| err.to_string()),
        }),
        "api",
    );
    Ok(StatusCode::NO_CONTENT)
}

pub async fn list_unit_actions(
    State(state): State<SharedState>,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    let conn = db_conn(&state)?;
    let unit = units::get(&conn, &id)
        .map_err(|err| bad_request(err.to_string()))?
        .ok_or_else(|| not_found("unit not found"))?;
    Ok(Json(unit_driver::action_defs(&unit.driver)))
}

pub async fn invoke_unit_action(
    State(state): State<SharedState>,
    Path((id, action)): Path<(String, String)>,
    Json(params): Json<Value>,
) -> Result<impl IntoResponse, ApiError> {
    let summary = summarize(&params);
    match unit_driver::invoke(&state, &id, &action, params).await {
        Ok(value) => {
            crate::util::audit(
                "unit.action",
                Some(&id),
                serde_json::json!({
                    "unit_id": id,
                    "action": action,
                    "params": summary,
                }),
                "api",
            );
            Ok(Json(value))
        }
        Err(err) => {
            crate::util::audit(
                "unit.action.failed",
                Some(&id),
                serde_json::json!({
                    "unit_id": id,
                    "action": action,
                    "params": summary,
                    "error": err.to_string(),
                }),
                "api",
            );
            Err(bad_request(err.to_string()))
        }
    }
}

/// GET /api/v1/system/units/{id}/logs?tail=200 —— 读取 console 日志尾部（B-08）。
pub async fn unit_logs(
    State(state): State<SharedState>,
    Path(id): Path<String>,
    Query(query): Query<UnitLogQuery>,
) -> Result<impl IntoResponse, ApiError> {
    {
        let conn = db_conn(&state)?;
        units::get(&conn, &id)
            .map_err(|err| bad_request(err.to_string()))?
            .ok_or_else(|| not_found("unit not found"))?;
    }
    let tail = query.tail.unwrap_or(200).clamp(1, 2000);
    Ok(Json(unit_driver::tail_console_log(&id, tail)))
}

pub async fn activate_unit(
    State(state): State<SharedState>,
    Path(id): Path<String>,
    headers: axum::http::HeaderMap,
) -> Result<impl IntoResponse, ApiError> {
    let unit = {
        let conn = db_conn(&state)?;
        units::get(&conn, &id)
            .map_err(|err| bad_request(err.to_string()))?
            .ok_or_else(|| not_found("unit not found"))?
    };
    if units::is_generic(&id) {
        jobs::activate_generic_unit(&state, &id, "api", jobs::client_key(&headers))
            .await
            .map_err(|err| bad_request(err.to_string()))?;
        unit_driver::refresh(&state, &id).await;
        crate::util::audit(
            "unit.activate",
            Some(&id),
            serde_json::json!({"unit_id": id, "kind": unit.kind}),
            "api",
        );
        return unit_after(&state, &id, &headers).await;
    }
    if !matches!(unit.kind.as_str(), "group" | "service") {
        return Err(bad_request(format!(
            "unit kind {} cannot be activated directly",
            unit.kind
        )));
    }
    let instance_id =
        units::instance_id_for(&state, &id).map_err(|err| bad_request(err.to_string()))?;
    jobs::start_instance(&state, &instance_id, "api", jobs::client_key(&headers))
        .await
        .map_err(|err| bad_request(err.to_string()))?;
    crate::util::audit(
        "unit.activate",
        Some(&id),
        serde_json::json!({"unit_id": id, "kind": unit.kind, "instance_id": instance_id}),
        "api",
    );
    unit_after(&state, &id, &headers).await
}

pub async fn deactivate_unit(
    State(state): State<SharedState>,
    Path(id): Path<String>,
    headers: axum::http::HeaderMap,
) -> Result<impl IntoResponse, ApiError> {
    let unit = {
        let conn = db_conn(&state)?;
        units::get(&conn, &id)
            .map_err(|err| bad_request(err.to_string()))?
            .ok_or_else(|| not_found("unit not found"))?
    };
    if units::is_generic(&id) {
        jobs::deactivate_generic_unit(&state, &id, "api", jobs::client_key(&headers))
            .await
            .map_err(|err| bad_request(err.to_string()))?;
        unit_driver::refresh(&state, &id).await;
        crate::util::audit(
            "unit.deactivate",
            Some(&id),
            serde_json::json!({"unit_id": id, "kind": unit.kind}),
            "api",
        );
        return unit_after(&state, &id, &headers).await;
    }
    if !matches!(unit.kind.as_str(), "group" | "service") {
        return Err(bad_request(format!(
            "unit kind {} cannot be deactivated directly",
            unit.kind
        )));
    }
    let instance_id =
        units::instance_id_for(&state, &id).map_err(|err| bad_request(err.to_string()))?;
    jobs::stop_instance(&state, &instance_id, "api", jobs::client_key(&headers))
        .await
        .map_err(|err| bad_request(err.to_string()))?;
    crate::util::audit(
        "unit.deactivate",
        Some(&id),
        serde_json::json!({"unit_id": id, "kind": unit.kind, "instance_id": instance_id}),
        "api",
    );
    unit_after(&state, &id, &headers).await
}

async fn unit_after(
    state: &SharedState,
    id: &str,
    headers: &HeaderMap,
) -> Result<Json<units::UnitView>, ApiError> {
    let can_settings = caller_can_settings(state, headers).await;
    let conn = db_conn(state)?;
    units::get(&conn, id)
        .map_err(|err| bad_request(err.to_string()))?
        .map(|unit| redact_unit_secrets(unit, can_settings))
        .map(Json)
        .ok_or_else(|| not_found("unit not found"))
}

#[cfg(test)]
mod tests {
    use super::redact_unit_secrets;
    use crate::api::handlers::testutil::request;
    #[test]
    fn unit_env_secrets_are_redacted_without_settings() {
        let unit = crate::units::UnitView {
            id: "unit:1".into(),
            kind: "container".into(),
            driver: "container".into(),
            name: "demo".into(),
            desired: "active".into(),
            generation: 0,
            node_id: None,
            labels: Default::default(),
            spec: serde_json::json!({
                "driver_spec": { "env": { "DB_PASSWORD": "top-secret", "PORT": "8080" } }
            }),
            created_at: String::new(),
            updated_at: String::new(),
            state: None,
            instances: Vec::new(),
        };
        let redacted = redact_unit_secrets(unit.clone(), false);
        assert_eq!(redacted.spec["driver_spec"]["env"]["DB_PASSWORD"], "***");
        assert_eq!(redacted.spec["driver_spec"]["env"]["PORT"], "***");
        let visible = redact_unit_secrets(unit, true);
        assert_eq!(
            visible.spec["driver_spec"]["env"]["DB_PASSWORD"],
            "top-secret"
        );
    }
    use crate::state::test_state;
    use axum::http::StatusCode;

    #[tokio::test]
    async fn jobs_endpoints_list_and_fetch() {
        let tmp = tempfile::tempdir().unwrap();
        let state = test_state(&tmp.path().join("t.db")).await;

        // A failed start leaves a job record behind.
        let (status, _) = request(
            &state,
            "POST",
            "/api/v1/instances/missing/start",
            None,
            None,
        )
        .await;
        assert_ne!(status, StatusCode::OK);

        let (status, body) = request(&state, "GET", "/api/v1/system/jobs", None, None).await;
        assert_eq!(status, StatusCode::OK);
        let jobs = body.as_array().expect("job list");
        assert_eq!(jobs.len(), 1);
        let id = jobs[0]["id"].as_str().unwrap().to_string();
        assert_eq!(jobs[0]["action"], "activate");
        assert_eq!(jobs[0]["state"], "failed");
        assert_eq!(jobs[0]["unit"], "service:missing");

        let (status, body) = request(
            &state,
            "GET",
            &format!("/api/v1/system/jobs/{id}"),
            None,
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["job"]["id"], id);
        assert!(body["events"].as_array().unwrap().len() >= 2);

        let (status, _) = request(
            &state,
            "GET",
            "/api/v1/system/jobs/does-not-exist",
            None,
            None,
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND);

        let (status, _) =
            request(&state, "GET", "/api/v1/system/jobs?state=nope", None, None).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn unit_endpoints_expose_instance_adapter() {
        let tmp = tempfile::tempdir().unwrap();
        let state = test_state(&tmp.path().join("t.db")).await;
        let (status, body) = request(
            &state,
            "POST",
            "/api/v1/instances",
            None,
            Some(serde_json::json!({
                "name": "UnitAPI",
                "port": 26580,
            })),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED);
        let instance_id = body["id"].as_str().unwrap().to_string();

        let (status, body) = request(&state, "GET", "/api/v1/system/units", None, None).await;
        assert_eq!(status, StatusCode::OK);
        let units = body.as_array().unwrap();
        assert_eq!(units.len(), 4);

        let (status, body) = request(
            &state,
            "GET",
            &format!("/api/v1/system/units/service:{instance_id}"),
            None,
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["kind"], "service");
        assert_eq!(body["spec"]["instance_id"], instance_id);
        assert_eq!(body["state"]["active_state"], "inactive");

        let (status, _) = request(
            &state,
            "GET",
            "/api/v1/system/units/missing-unit",
            None,
            None,
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND);

        // network/timer are not directly activatable through the facade
        let (status, _) = request(
            &state,
            "POST",
            &format!("/api/v1/system/units/network:{instance_id}/activate"),
            None,
            None,
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn generic_process_unit_lifecycle() {
        let tmp = tempfile::tempdir().unwrap();
        let state = test_state(&tmp.path().join("t.db")).await;
        let workdir = tmp.path().join("work");

        let (status, body) = request(
            &state,
            "POST",
            "/api/v1/system/units",
            None,
            Some(serde_json::json!({
                "name": "sleepy",
                "driver": "process",
                "spec": {
                    "command": "/bin/cat",
                    // 测试用 force 避免 graceful 的 30s 等待；默认 stop_mode 的
                    // 校验与语义由 unit_driver 单测覆盖。
                    "stop_mode": "force",
                    "workdir": workdir.to_str().unwrap()
                }
            })),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
        let id = body["id"].as_str().unwrap().to_string();
        assert!(id.starts_with("unit:"));
        assert_eq!(body["driver"], "process");
        assert_eq!(body["desired"], "inactive");
        assert_eq!(body["state"]["active_state"], "inactive");

        let (status, templates) =
            request(&state, "GET", "/api/v1/system/unit-templates", None, None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(templates.as_array().unwrap().len(), 4);

        let (status, body) = request(
            &state,
            "POST",
            &format!("/api/v1/system/units/{id}/activate"),
            None,
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["state"]["active_state"], "active");
        assert!(body["instances"][0]["pid"].as_u64().unwrap_or_default() > 0);

        let (status, body) = request(
            &state,
            "GET",
            &format!("/api/v1/system/units/{id}/actions"),
            None,
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body[0]["name"], "command");

        let (status, _) = request(
            &state,
            "POST",
            &format!("/api/v1/system/units/{id}/deactivate"),
            None,
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let (status, body) = request(
            &state,
            "GET",
            &format!("/api/v1/system/units/{id}"),
            None,
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["state"]["active_state"], "inactive");

        let (status, _) = request(
            &state,
            "DELETE",
            &format!("/api/v1/system/units/{id}"),
            None,
            None,
        )
        .await;
        assert_eq!(status, StatusCode::NO_CONTENT);
    }

    #[tokio::test]
    async fn container_unit_crud_without_engine() {
        let tmp = tempfile::tempdir().unwrap();
        let state = test_state(&tmp.path().join("t.db")).await;
        let (status, body) = request(
            &state,
            "POST",
            "/api/v1/system/units",
            None,
            Some(serde_json::json!({
                "name": "nginx",
                "kind": "container",
                "driver": "container",
                "spec": {
                    "image": "nginx:alpine",
                    "engine": "podman",
                    "port": 8088,
                    "container_port": 80
                }
            })),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
        let id = body["id"].as_str().unwrap().to_string();
        assert_eq!(body["kind"], "container");
        assert_eq!(body["driver"], "container");
        assert_eq!(body["spec"]["driver_spec"]["engine"], "podman");

        // 引擎不可用时 stop 失败必须传播（B-03）：非 force 删除返回 502；
        // 显式 ?force=true 才允许删记录。若本机恰好有可用的 podman，
        // stop 可能直接成功，此时首次 DELETE 返回 204。
        let (status, _) = request(
            &state,
            "DELETE",
            &format!("/api/v1/system/units/{id}"),
            None,
            None,
        )
        .await;
        if status != StatusCode::NO_CONTENT {
            assert_eq!(status, StatusCode::BAD_GATEWAY);
            let (status, _) = request(
                &state,
                "DELETE",
                &format!("/api/v1/system/units/{id}?force=true"),
                None,
                None,
            )
            .await;
            assert_eq!(status, StatusCode::NO_CONTENT);
        }
    }

    #[tokio::test]
    async fn unit_logs_endpoint_returns_empty_for_missing_file() {
        let tmp = tempfile::tempdir().unwrap();
        let state = test_state(&tmp.path().join("t.db")).await;
        let (status, body) = request(
            &state,
            "POST",
            "/api/v1/system/units",
            None,
            Some(serde_json::json!({
                "name": "logs-unit",
                "driver": "process",
                "spec": {"command": "/bin/true"},
            })),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
        let id = body["id"].as_str().unwrap().to_string();

        let (status, body) = request(
            &state,
            "GET",
            &format!("/api/v1/system/units/{id}/logs?tail=10"),
            None,
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert!(
            body.as_array()
                .map(|lines| lines.is_empty())
                .unwrap_or(false)
        );

        let (status, _) = request(
            &state,
            "GET",
            "/api/v1/system/units/missing-unit/logs",
            None,
            None,
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn generic_unit_rejects_unknown_driver() {
        let tmp = tempfile::tempdir().unwrap();
        let state = test_state(&tmp.path().join("t.db")).await;
        let (status, _) = request(
            &state,
            "POST",
            "/api/v1/system/units",
            None,
            Some(serde_json::json!({
                "name": "dockerish",
                "driver": "docker",
                "spec": {"image": "alpine"}
            })),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }
}
