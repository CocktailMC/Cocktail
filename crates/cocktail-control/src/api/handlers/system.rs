use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use cocktail_unit::JobState;
use serde::Deserialize;

use crate::api::handlers::{ApiError, ErrorBody, bad_request, db_conn, not_found};
use crate::jobs;
use crate::state::SharedState;
use crate::units;

#[derive(Debug, Deserialize)]
pub struct UnitQuery {
    pub kind: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct JobQuery {
    pub unit: Option<String>,
    pub state: Option<String>,
    pub limit: Option<usize>,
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
    jobs::list(&conn, &filter)
        .map(Json)
        .map_err(|err| bad_request(err.to_string()))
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
    Ok(Json(serde_json::json!({
        "job": job,
        "events": events,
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
    Query(query): Query<UnitQuery>,
) -> Result<impl IntoResponse, ApiError> {
    let conn = db_conn(&state)?;
    units::list(&conn, query.kind.as_deref())
        .map(Json)
        .map_err(|err| bad_request(err.to_string()))
}

pub async fn get_unit(
    State(state): State<SharedState>,
    Path(id): Path<String>,
) -> Result<impl IntoResponse, ApiError> {
    let conn = db_conn(&state)?;
    let unit = units::get(&conn, &id)
        .map_err(|err| bad_request(err.to_string()))?
        .ok_or_else(|| not_found("unit not found"))?;
    Ok(Json(unit))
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
    unit_after(&state, &id)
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
    unit_after(&state, &id)
}

fn unit_after(state: &SharedState, id: &str) -> Result<Json<units::UnitView>, ApiError> {
    let conn = db_conn(state)?;
    units::get(&conn, id)
        .map_err(|err| bad_request(err.to_string()))?
        .map(Json)
        .ok_or_else(|| not_found("unit not found"))
}

#[cfg(test)]
mod tests {
    use crate::api::handlers::testutil::request;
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
}
