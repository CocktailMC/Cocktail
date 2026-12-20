use crate::api::handlers::{
    ErrorBody, auth_db_error, bad_request, bearer_from_headers, current_admin, current_admin_on,
    db_conn,
};
use crate::state::SharedState;
use crate::util;
use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};

#[derive(Deserialize)]
pub struct SetupRequest {
    pub username: String,
    pub password: String,
    #[serde(default)]
    pub panel_name: Option<String>,
    #[serde(default)]
    pub database: Option<crate::db_config::DatabaseConfig>,
}

#[derive(Deserialize)]
pub struct LoginRequest {
    pub username: String,
    pub password: String,
    #[serde(default)]
    pub totp_code: Option<u32>,
}

#[derive(Serialize)]
pub struct SessionResponse {
    pub token: String,
    pub csrf_token: String,
    pub username: String,
    pub panel_name: String,
    pub role: String,
    pub permissions: Vec<String>,
    pub expires_at: String,
}
#[derive(Serialize)]
pub struct MeResponse {
    pub username: String,
    pub role: String,
    pub panel_name: String,
    pub created_at: String,
    pub permissions: Vec<String>,
}

#[derive(Deserialize)]
pub struct ChangePasswordRequest {
    pub current_password: String,
    pub new_password: String,
}

fn session_payload(
    token: String,
    csrf: String,
    expires_at: String,
    admin: &crate::db::AdminRow,
    panel_name: String,
) -> SessionResponse {
    SessionResponse {
        token,
        csrf_token: csrf,
        username: admin.username.clone(),
        panel_name,
        role: admin.role.clone(),
        permissions: crate::auth::permissions(&admin.role)
            .into_iter()
            .map(|s| s.to_string())
            .collect(),
        expires_at,
    }
}

fn panel_name_of(conn: &crate::db_backend::Connection) -> String {
    crate::db::panel(conn)
        .map(|p| p.panel_name)
        .unwrap_or_else(|_| "Cocktail Manager".into())
}

/// 会话 Cookie 的有效期（秒），与 `SESSION_TTL_HOURS` 保持一致。
fn session_cookie_max_age() -> i64 {
    crate::auth::SESSION_TTL_HOURS * 3600
}

/// 仅当部署在 HTTPS（或显式设置了 `COCKTAIL_COOKIE_SECURE=1`）时追加
/// `Secure`，避免本机 HTTP 面板因 Secure Cookie 无法回传而登录失效。
fn cookie_secure() -> bool {
    std::env::var("COCKTAIL_COOKIE_SECURE")
        .ok()
        .is_some_and(|v| {
            matches!(
                v.trim().to_ascii_lowercase().as_str(),
                "1" | "true" | "yes" | "on"
            )
        })
}

/// `Set-Cookie` 值：HttpOnly + SameSite=Strict，JS 无法读取，SSRF/XSS 无法
/// 直接窃取会话（评审 D-01）。
fn session_cookie(token: &str) -> String {
    let mut cookie = format!(
        "cocktail_token={token}; Path=/; HttpOnly; SameSite=Strict; Max-Age={}",
        session_cookie_max_age()
    );
    if cookie_secure() {
        cookie.push_str("; Secure");
    }
    cookie
}

fn clear_session_cookie() -> String {
    let mut cookie = "cocktail_token=; Path=/; HttpOnly; SameSite=Strict; Max-Age=0".to_string();
    if cookie_secure() {
        cookie.push_str("; Secure");
    }
    cookie
}

fn append_set_cookie(mut res: Response, cookie: &str) -> Response {
    if let Ok(value) = axum::http::HeaderValue::from_str(cookie) {
        res.headers_mut()
            .append(axum::http::header::SET_COOKIE, value);
    }
    res
}

fn with_session_cookie(res: Response, token: &str) -> Response {
    append_set_cookie(res, &session_cookie(token))
}

pub async fn setup(
    State(state): State<SharedState>,
    Json(body): Json<SetupRequest>,
) -> impl IntoResponse {
    let mut setup_guard = state.setup_lock.clone().lock_owned().await;
    let username = match crate::auth::validate_username(&body.username) {
        Ok(u) => u,
        Err(e) => return bad_request(e.to_string()).into_response(),
    };
    if let Err(e) = crate::auth::validate_password(&body.password) {
        return bad_request(e.to_string()).into_response();
    }
    {
        let conn = match db_conn(&state) {
            Ok(conn) => conn,
            Err(resp) => return resp.into_response(),
        };
        match crate::auth::setup_required(&conn) {
            Ok(true) => {}
            Ok(false) => {
                return (
                    StatusCode::CONFLICT,
                    Json(ErrorBody {
                        error: "最高管理员已初始化".into(),
                    }),
                )
                    .into_response();
            }
            Err(_) => {
                return (
                    StatusCode::SERVICE_UNAVAILABLE,
                    Json(ErrorBody {
                        error: "无法读取初始化状态".into(),
                    }),
                )
                    .into_response();
            }
        }
    }
    let hash = match crate::auth::hash_password(&body.password) {
        Ok(h) => h,
        Err(e) => return bad_request(e.to_string()).into_response(),
    };
    if let Some(config) = body.database {
        let persist = state.persist_lock.clone().lock_owned().await;
        if state.db.kind() == crate::db_backend::DatabaseKind::Sqlite
            && config.kind != crate::db_backend::DatabaseKind::Sqlite
            && (!state.instances.read().await.is_empty()
                || !state.schedules.read().await.is_empty())
        {
            return bad_request("已有实例或计划任务，请先迁移数据库").into_response();
        }
        let pool = state.db.clone();
        // Keep both locks alive until configuration finishes even if the client disconnects.
        setup_guard = match tokio::task::spawn_blocking(move || {
            let _persist = persist;
            (pool.configure(config), setup_guard)
        })
        .await
        {
            Ok((Ok(()), guard)) => guard,
            Ok((Err(e), _)) => return bad_request(e.to_string()).into_response(),
            Err(_) => return bad_request("数据库初始化任务失败").into_response(),
        };
    }

    let conn = match db_conn(&state) {
        Ok(c) => c,
        Err(resp) => return resp.into_response(),
    };
    let tx = match conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate) {
        Ok(tx) => tx,
        Err(e) => return bad_request(e.to_string()).into_response(),
    };
    match crate::auth::setup_required(&tx) {
        Ok(true) => {}
        Ok(false) => {
            return (
                StatusCode::CONFLICT,
                Json(ErrorBody {
                    error: "最高管理员已初始化".into(),
                }),
            )
                .into_response();
        }
        Err(e) => return bad_request(e.to_string()).into_response(),
    }

    if let Some(name) = body.panel_name.as_deref() {
        if let Err(e) = crate::db::update_panel(&tx, Some(name), None) {
            return bad_request(e.to_string()).into_response();
        }
    }

    let now = chrono::Utc::now().to_rfc3339();
    let admin = match crate::db::insert_superadmin(&tx, &username, &hash, &now) {
        Ok(a) => a,
        Err(e) => return bad_request(e.to_string()).into_response(),
    };
    let (token, csrf) = match crate::auth::create_session(&tx, &admin) {
        Ok(t) => t,
        Err(e) => return bad_request(e.to_string()).into_response(),
    };
    let expires_at =
        (chrono::Utc::now() + chrono::Duration::hours(crate::auth::SESSION_TTL_HOURS)).to_rfc3339();
    let panel_name = panel_name_of(&tx);
    if let Err(e) = tx.commit() {
        return bad_request(e.to_string()).into_response();
    }
    drop(setup_guard);
    crate::util::audit(
        "auth.setup",
        None,
        serde_json::json!({ "username": admin.username }),
        "setup",
    );
    let payload = session_payload(token.clone(), csrf, expires_at, &admin, panel_name);
    with_session_cookie(Json(payload).into_response(), &token)
}

pub async fn test_database(
    State(state): State<SharedState>,
    Json(config): Json<crate::db_config::DatabaseConfig>,
) -> Response {
    let _setup = state.setup_lock.lock().await;
    let conn = match db_conn(&state) {
        Ok(conn) => conn,
        Err(resp) => return resp.into_response(),
    };
    match crate::auth::setup_required(&conn) {
        Ok(true) => {}
        Ok(false) => {
            return (
                StatusCode::FORBIDDEN,
                Json(ErrorBody {
                    error: "数据库仅可在首次部署时配置".into(),
                }),
            )
                .into_response();
        }
        Err(_) => {
            return (
                StatusCode::SERVICE_UNAVAILABLE,
                Json(ErrorBody {
                    error: "无法读取初始化状态".into(),
                }),
            )
                .into_response();
        }
    }
    drop(conn);
    match tokio::task::spawn_blocking(move || crate::db_config::test_connection(&config)).await {
        Ok(Ok(())) => Json(serde_json::json!({"ok": true})).into_response(),
        Ok(Err(e)) => bad_request(e.to_string()).into_response(),
        Err(_) => bad_request("数据库连接检测失败").into_response(),
    }
}

pub async fn login(
    State(state): State<SharedState>,
    connect_info: axum::extract::ConnectInfo<std::net::SocketAddr>,
    Json(body): Json<LoginRequest>,
) -> impl IntoResponse {
    let username = match crate::auth::validate_username(&body.username) {
        Ok(name) if body.password.len() <= 128 => name,
        _ => {
            return (
                StatusCode::UNAUTHORIZED,
                Json(ErrorBody {
                    error: "用户名或密码不正确".into(),
                }),
            )
                .into_response();
        }
    };
    // 直接使用 TCP 对端 IP 作为限流键，不再信任 X-Forwarded-For，
    // 否则攻击者可以通过伪造该头绕过登录限速。
    // 如需在反代后保留真实客户端 IP，请在反代层做 SNAT 而非依赖应用层头。
    let peer = connect_info.0.ip().to_string();
    let rate_key = format!("{peer}|{}", username.to_ascii_lowercase());
    let decision = state.login_limiter.check(&rate_key);
    if !decision.allowed {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            [("retry-after", decision.retry_after_secs.to_string())],
            Json(ErrorBody {
                error: "登录尝试过于频繁，请稍后再试".into(),
            }),
        )
            .into_response();
    }

    let conn = match db_conn(&state) {
        Ok(c) => c,
        Err(resp) => return resp.into_response(),
    };
    let setup_required = match crate::auth::setup_required(&conn) {
        Ok(required) => required,
        Err(e) => return crate::auth_database_unavailable(e),
    };
    if setup_required {
        return (
            StatusCode::FORBIDDEN,
            Json(ErrorBody {
                error: "需要先完成最高管理员初始化".into(),
            }),
        )
            .into_response();
    }
    let locked = match crate::db::login_locked(&conn, &username) {
        Ok(locked) => locked,
        Err(e) => {
            tracing::error!(error = %e, "cannot read account login lock");
            return (
                StatusCode::SERVICE_UNAVAILABLE,
                Json(ErrorBody {
                    error: "无法验证登录状态，请稍后重试".into(),
                }),
            )
                .into_response();
        }
    };
    if !crate::auth::login_allowed(&rate_key) || locked {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            Json(ErrorBody {
                error: "登录失败次数过多，请稍后再试".into(),
            }),
        )
            .into_response();
    }
    let found = match crate::db::admin_by_username(&conn, &username) {
        Ok(admin) => admin,
        Err(e) => return crate::auth_database_unavailable(e),
    };
    drop(conn);
    // Bound memory-intensive password checks without blocking async workers or
    // occupying database connections. A disconnected client still holds its
    // permit until the blocking task finishes.
    let ok = if let Some(admin) = &found {
        let Ok(permit) = state.login_workers.clone().try_acquire_owned() else {
            return (
                StatusCode::TOO_MANY_REQUESTS,
                [("retry-after", "2")],
                Json(ErrorBody {
                    error: "登录验证繁忙，请稍后重试".into(),
                }),
            )
                .into_response();
        };
        let hash = admin.password_hash.clone();
        match tokio::task::spawn_blocking(move || {
            let _permit = permit;
            crate::auth::verify_password(&body.password, &hash)
        })
        .await
        {
            Ok(ok) => ok,
            Err(_) => {
                return (
                    StatusCode::SERVICE_UNAVAILABLE,
                    Json(ErrorBody {
                        error: "无法验证登录状态，请稍后重试".into(),
                    }),
                )
                    .into_response();
            }
        }
    } else {
        false
    };
    let conn = match db_conn(&state) {
        Ok(conn) => conn,
        Err(resp) => return resp.into_response(),
    };
    if !ok {
        crate::auth::login_failed(&rate_key);
        if found.is_some() {
            if let Err(e) = crate::db::record_login_failure(
                &conn,
                &username,
                crate::auth::LOGIN_WINDOW.as_secs() as i64,
                crate::auth::LOGIN_LOCK.as_secs() as i64,
            ) {
                return crate::auth_database_unavailable(e);
            }
        }
        crate::util::audit(
            "auth.login_failed",
            None,
            serde_json::json!({ "username": username, "peer": peer }),
            "login",
        );
        return (
            StatusCode::UNAUTHORIZED,
            Json(ErrorBody {
                error: "用户名或密码不正确".into(),
            }),
        )
            .into_response();
    }
    let admin = found.expect("checked");
    // Password verification is deliberately outside the write lock. Re-read the
    // account under that lock so a reset cannot race the issuance of a session.
    let tx = match conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate) {
        Ok(tx) => tx,
        Err(e) => return crate::auth_database_unavailable(e),
    };
    let admin = match crate::db::admin_by_id(&tx, admin.id) {
        Ok(Some(current))
            if current.password_hash == admin.password_hash
                && current.role == admin.role
                && current.username == admin.username =>
        {
            current
        }
        Ok(_) => {
            return (
                StatusCode::UNAUTHORIZED,
                Json(ErrorBody {
                    error: "账号已变更，请重新登录".into(),
                }),
            )
                .into_response();
        }
        Err(e) => return crate::auth_database_unavailable(e),
    };
    let (totp_enabled, totp_secret) = match crate::db::admin_totp_state(&tx, admin.id) {
        Ok(state) => state,
        Err(e) => {
            tracing::error!(error = %e, admin_id = admin.id, "cannot read 2FA state");
            return (
                StatusCode::SERVICE_UNAVAILABLE,
                Json(ErrorBody {
                    error: "无法验证 2FA 状态，请稍后重试".into(),
                }),
            )
                .into_response();
        }
    };
    match crate::db::login_locked(&tx, &username) {
        Ok(false) => {}
        Ok(true) => {
            return (
                StatusCode::TOO_MANY_REQUESTS,
                Json(ErrorBody {
                    error: "登录失败次数过多，请稍后再试".into(),
                }),
            )
                .into_response();
        }
        Err(e) => return crate::auth_database_unavailable(e),
    }
    if totp_enabled {
        let Some(totp_secret) = totp_secret.filter(|secret| !secret.trim().is_empty()) else {
            tracing::error!(admin_id = admin.id, "2FA enabled but secret missing");
            return (
                StatusCode::SERVICE_UNAVAILABLE,
                Json(ErrorBody {
                    error: "2FA 配置异常，无法登录".into(),
                }),
            )
                .into_response();
        };
        match body.totp_code {
            Some(code) if crate::totp::verify_code(&totp_secret, code) => {}
            Some(_) => {
                crate::auth::login_failed(&rate_key);
                drop(tx);
                if let Err(e) = crate::db::record_login_failure(
                    &conn,
                    &username,
                    crate::auth::LOGIN_WINDOW.as_secs() as i64,
                    crate::auth::LOGIN_LOCK.as_secs() as i64,
                ) {
                    return crate::auth_database_unavailable(e);
                }
                crate::util::audit(
                    "auth.2fa_failed",
                    None,
                    serde_json::json!({
                        "username": username, "peer": peer
                    }),
                    "login",
                );
                return (
                    StatusCode::UNAUTHORIZED,
                    Json(ErrorBody {
                        error: "2FA 验证码不正确".into(),
                    }),
                )
                    .into_response();
            }
            None => {
                crate::auth::login_failed(&rate_key);
                return (
                    StatusCode::UNAUTHORIZED,
                    Json(ErrorBody {
                        error: "需要 2FA 验证码".into(),
                    }),
                )
                    .into_response();
            }
        }
    }
    if let Err(e) = crate::db::clear_login_failures(&tx, &admin.username) {
        return crate::auth_database_unavailable(e);
    }
    let (token, csrf) = match crate::auth::create_session(&tx, &admin) {
        Ok(t) => t,
        Err(e) => return crate::auth_database_unavailable(e),
    };
    if let Err(e) = tx.commit() {
        return crate::auth_database_unavailable(e);
    }
    state.login_limiter.reset(&rate_key);
    crate::auth::login_succeeded(&rate_key);
    let expires_at =
        (chrono::Utc::now() + chrono::Duration::hours(crate::auth::SESSION_TTL_HOURS)).to_rfc3339();
    let panel_name = panel_name_of(&conn);
    crate::util::audit(
        "auth.login",
        None,
        serde_json::json!({ "username": admin.username, "role": admin.role }),
        &admin.username,
    );
    let payload = session_payload(token.clone(), csrf, expires_at, &admin, panel_name);
    with_session_cookie(Json(payload).into_response(), &token)
}

fn cookie_token(headers: &HeaderMap) -> Option<String> {
    headers
        .get(axum::http::header::COOKIE)
        .and_then(|v| v.to_str().ok())
        .and_then(|raw| {
            raw.split(';').find_map(|pair| {
                let pair = pair.trim();
                pair.strip_prefix("cocktail_token=")
                    .filter(|v| !v.is_empty())
                    .map(str::to_string)
            })
        })
}

/// 认证中间件为 Cookie 会话注入了等价的 Bearer 头；这里也直接兼容 Cookie，
/// 保证绕过中间件的测试/嵌入式调用同样可以登出。
fn logout_token(headers: &HeaderMap) -> Option<String> {
    bearer_from_headers(headers).or_else(|| cookie_token(headers))
}

pub async fn logout(State(state): State<SharedState>, headers: HeaderMap) -> Response {
    if let Some(token) = logout_token(&headers) {
        let conn = match db_conn(&state) {
            Ok(conn) => conn,
            Err(resp) => return resp.into_response(),
        };
        if let Err(e) = crate::db::delete_session(&conn, &token) {
            return crate::auth_database_unavailable(e);
        }
    }
    append_set_cookie(
        StatusCode::NO_CONTENT.into_response(),
        &clear_session_cookie(),
    )
}

pub async fn me(State(state): State<SharedState>, headers: HeaderMap) -> Response {
    let admin = match current_admin(&state, &headers).await {
        Ok(a) => a,
        Err(resp) => return resp.into_response(),
    };
    let conn = match db_conn(&state) {
        Ok(c) => c,
        Err(resp) => return resp.into_response(),
    };
    let panel_name = panel_name_of(&conn);
    Json(MeResponse {
        username: admin.username.clone(),
        role: admin.role.clone(),
        panel_name,
        created_at: admin.created_at,
        permissions: crate::auth::permissions(&admin.role)
            .into_iter()
            .map(|s| s.to_string())
            .collect(),
    })
    .into_response()
}

pub async fn change_password(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Json(body): Json<ChangePasswordRequest>,
) -> Response {
    if let Err(e) = crate::auth::validate_password(&body.new_password) {
        return bad_request(e.to_string()).into_response();
    }
    let admin = match current_admin(&state, &headers).await {
        Ok(a) => a,
        Err(resp) => return resp.into_response(),
    };
    if !crate::auth::verify_password(&body.current_password, &admin.password_hash) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(ErrorBody {
                error: "当前密码不正确".into(),
            }),
        )
            .into_response();
    }
    let hash = match crate::auth::hash_password(&body.new_password) {
        Ok(h) => h,
        Err(e) => return bad_request(e.to_string()).into_response(),
    };
    let conn = match db_conn(&state) {
        Ok(c) => c,
        Err(resp) => return resp.into_response(),
    };
    let tx = match conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate) {
        Ok(tx) => tx,
        Err(e) => return crate::auth_database_unavailable(e),
    };
    match current_admin_on(&state, &headers, &tx) {
        Ok(current) if current.id == admin.id && current.password_hash == admin.password_hash => {}
        Ok(_) => return StatusCode::UNAUTHORIZED.into_response(),
        Err(resp) => return resp.into_response(),
    }
    let rotated = (|| -> anyhow::Result<_> {
        let updated = crate::db::replace_password(&tx, &admin, &hash)?;
        let (token, csrf) = crate::auth::create_session(&tx, &updated)?;
        tx.commit()?;
        Ok((updated, token, csrf))
    })();
    let (admin, token, csrf) = match rotated {
        Ok(session) => session,
        Err(e) => return crate::auth_database_unavailable(e),
    };
    let expires_at =
        (chrono::Utc::now() + chrono::Duration::hours(crate::auth::SESSION_TTL_HOURS)).to_rfc3339();
    crate::util::audit(
        "auth.password",
        None,
        serde_json::json!({ "username": admin.username }),
        &admin.username,
    );
    let payload = session_payload(
        token.clone(),
        csrf,
        expires_at,
        &admin,
        panel_name_of(&conn),
    );
    with_session_cookie(Json(payload).into_response(), &token)
}

pub async fn totp_setup(
    State(state): State<SharedState>,
    headers: HeaderMap,
) -> Result<impl IntoResponse, (StatusCode, Json<ErrorBody>)> {
    let conn = db_conn(&state)?;
    let tx = conn
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(auth_db_error)?;
    let admin = current_admin_on(&state, &headers, &tx)?;
    // 已启用 2FA 时不允许用现存会话静默换绑新的认证器密钥：否则会话被劫持后
    // 可以覆盖 pending secret 并用自己的 TOTP 重新开启 2FA。必须先用
    // 密码 + 当前 TOTP 关闭 2FA（/auth/2fa/disable），再重新绑定。
    if crate::db::admin_2fa_enabled(&tx, admin.id).map_err(auth_db_error)? {
        return Err(bad_request(
            "2FA 已启用；请先验证当前密码与动态码关闭后再重新绑定",
        ));
    }
    let secret = crate::totp::generate_secret().map_err(|e| bad_request(e.to_string()))?;
    let url = crate::totp::otpauth_url(&secret, &admin.username, "Cocktail Manager");
    crate::db::set_admin_totp_pending(&tx, admin.id, &secret).map_err(auth_db_error)?;
    tx.commit().map_err(auth_db_error)?;
    Ok(Json(
        serde_json::json!({ "secret": secret, "otpauth_url": url }),
    ))
}

#[derive(Deserialize)]
pub struct TotpVerifyBody {
    pub code: u32,
}

pub async fn totp_verify(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Json(body): Json<TotpVerifyBody>,
) -> Result<impl IntoResponse, (StatusCode, Json<ErrorBody>)> {
    let conn = db_conn(&state)?;
    let tx = conn
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(auth_db_error)?;
    let admin = current_admin_on(&state, &headers, &tx)?;
    let (already_enabled, secret) =
        crate::db::admin_totp_state(&tx, admin.id).map_err(auth_db_error)?;
    let secret = secret.unwrap_or_default();
    if secret.is_empty() {
        return Err(bad_request("2FA not set up"));
    }
    if !crate::totp::verify_code(&secret, body.code) {
        return Err(bad_request("invalid 2FA code"));
    }
    if !already_enabled {
        crate::db::enable_admin_totp(&tx, admin.id).map_err(auth_db_error)?;
        let token = bearer_from_headers(&headers).unwrap_or_default();
        crate::db::revoke_other_sessions(&tx, admin.id, &token).map_err(auth_db_error)?;
    }
    tx.commit().map_err(auth_db_error)?;
    util::audit(
        "auth.2fa_verify",
        None,
        serde_json::json!({ "username": admin.username }),
        "api",
    );
    Ok(Json(serde_json::json!({ "ok": true })))
}

pub async fn totp_status(
    State(state): State<SharedState>,
    headers: HeaderMap,
) -> Result<impl IntoResponse, (StatusCode, Json<ErrorBody>)> {
    let conn = db_conn(&state)?;
    let admin = current_admin_on(&state, &headers, &conn)?;
    let enabled = crate::db::admin_2fa_enabled(&conn, admin.id).map_err(auth_db_error)?;
    Ok(Json(serde_json::json!({ "enabled": enabled })))
}

#[derive(Deserialize)]
pub struct TotpDisableBody {
    pub password: String,
    pub code: u32,
}

/// 关闭 2FA 必须二次验证：当前密码 + 当前 TOTP 码（评审 D-02）。
/// 仅持有已登录会话不能解除账号最后一道锁，防止会话被劫持后静默关 2FA。
pub async fn totp_disable(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Json(body): Json<TotpDisableBody>,
) -> Result<impl IntoResponse, (StatusCode, Json<ErrorBody>)> {
    let admin = current_admin(&state, &headers).await?;
    if !crate::auth::verify_password(&body.password, &admin.password_hash) {
        util::audit(
            "auth.2fa_disable_denied",
            None,
            serde_json::json!({ "username": admin.username, "reason": "password" }),
            &admin.username,
        );
        return Err((
            StatusCode::UNAUTHORIZED,
            Json(ErrorBody {
                error: "当前密码不正确".into(),
            }),
        ));
    }
    let conn = db_conn(&state)?;
    let tx = conn
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(auth_db_error)?;
    let current = current_admin_on(&state, &headers, &tx)?;
    if current.id != admin.id || current.password_hash != admin.password_hash {
        return Err(bad_request("账号已变更，请重新登录"));
    }
    let (enabled, secret) = crate::db::admin_totp_state(&tx, admin.id).map_err(auth_db_error)?;
    let secret = secret.unwrap_or_default();
    if !enabled || secret.is_empty() {
        return Err(bad_request("2FA 未启用"));
    }
    if !crate::totp::verify_code(&secret, body.code) {
        drop(tx);
        util::audit(
            "auth.2fa_disable_denied",
            None,
            serde_json::json!({ "username": admin.username, "reason": "totp" }),
            &admin.username,
        );
        return Err((
            StatusCode::UNAUTHORIZED,
            Json(ErrorBody {
                error: "2FA 验证码不正确".into(),
            }),
        ));
    }
    crate::db::set_admin_totp(&tx, admin.id, None).map_err(auth_db_error)?;
    let token = bearer_from_headers(&headers).unwrap_or_default();
    crate::db::revoke_other_sessions(&tx, admin.id, &token).map_err(auth_db_error)?;
    tx.commit().map_err(auth_db_error)?;
    util::audit(
        "auth.2fa_disable",
        None,
        serde_json::json!({ "username": admin.username }),
        &admin.username,
    );
    Ok(Json(serde_json::json!({ "ok": true })))
}

#[cfg(test)]
mod tests {
    use super::super::testutil::request;
    use crate::state::test_state;
    use axum::body::Body;
    use axum::http::{HeaderMap, Request, StatusCode};
    use http_body_util::BodyExt;
    use tower::ServiceExt;

    async fn setup_state() -> (tempfile::TempDir, crate::state::SharedState) {
        let tmp = tempfile::tempdir().unwrap();
        let state = test_state(&tmp.path().join("t.db")).await;
        (tmp, state)
    }

    #[tokio::test]
    async fn database_selection_is_available_only_before_initialization() {
        let (_tmp, state) = setup_state().await;
        let (status, _) = request(
            &state,
            "POST",
            "/api/v1/setup/database/test",
            None,
            Some(serde_json::json!({"kind":"postgresql","primary_url":"invalid"})),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        let (status, _) = request(
            &state,
            "POST",
            "/api/v1/setup/database/test",
            None,
            Some(serde_json::json!({"kind":"sqlite"})),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let (status, _) = request(&state, "POST", "/api/v1/setup", None, Some(serde_json::json!({"username":"database-owner","password":"test-password-123","database":{"kind":"sqlite"}}))).await;
        assert_eq!(status, StatusCode::OK);
        let (status, _) = request(
            &state,
            "POST",
            "/api/v1/setup/database/test",
            None,
            Some(serde_json::json!({"kind":"sqlite"})),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn enabled_totp_with_missing_or_invalid_database_secret_blocks_login() {
        let (_tmp, state) = setup_state().await;
        let credentials =
            serde_json::json!({"username":"totp-broken-owner", "password":"initial-password-123"});
        let (status, _) = request(
            &state,
            "POST",
            "/api/v1/setup",
            None,
            Some(credentials.clone()),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        for secret in [
            rusqlite::types::Value::Null,
            rusqlite::types::Value::Blob(vec![1, 2, 3]),
        ] {
            {
                let conn = state.db.get().unwrap();
                conn.execute(
                    "UPDATE admins SET totp_enabled = 1, totp_secret = ?1",
                    rusqlite::params![secret],
                )
                .unwrap();
            }
            let (status, body) = request(
                &state,
                "POST",
                "/api/v1/auth/login",
                None,
                Some(credentials.clone()),
            )
            .await;
            assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");
            assert!(body.get("token").is_none());
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn concurrent_setup_creates_only_one_admin_and_own_session() {
        let (_tmp, state) = setup_state().await;
        let barrier = std::sync::Arc::new(tokio::sync::Barrier::new(2));
        let spawn = |username: &'static str| {
            let state = state.clone();
            let barrier = barrier.clone();
            tokio::spawn(async move {
                barrier.wait().await;
                let response = request(&state, "POST", "/api/v1/setup", None,
                    Some(serde_json::json!({ "username": username, "password": "initial-password-123" }))).await;
                (username, response)
            })
        };
        let first = spawn("first-owner");
        let second = spawn("second-owner");
        let (first, second) = tokio::join!(first, second);
        let responses = [first.unwrap(), second.unwrap()];
        assert_eq!(
            responses
                .iter()
                .filter(|(_, (status, _))| *status == StatusCode::OK)
                .count(),
            1
        );
        assert_eq!(
            responses
                .iter()
                .filter(|(_, (status, _))| *status == StatusCode::CONFLICT)
                .count(),
            1
        );
        let (username, (_, body)) = responses
            .iter()
            .find(|(_, (status, _))| *status == StatusCode::OK)
            .unwrap();
        let conn = state.db.get().unwrap();
        assert_eq!(crate::db::list_admins(&conn).unwrap().len(), 1);
        let session = crate::db::session_lookup(&conn, body["token"].as_str().unwrap())
            .unwrap()
            .unwrap();
        assert_eq!(session.admin.username, *username);
    }

    /// 现有 `testutil::request` 只返回 `(status, json)`；Cookie 断言需要响应头，
    /// 这里在 auth handler 内部构造同源请求并额外返回 headers。
    async fn request_with_headers(
        state: &crate::state::SharedState,
        method: &str,
        uri: &str,
        headers: &[(&str, String)],
        body: Option<serde_json::Value>,
    ) -> (StatusCode, HeaderMap, serde_json::Value) {
        let mut builder = Request::builder().method(method).uri(uri);
        for (name, value) in headers {
            builder = builder.header(*name, value.as_str());
        }
        builder = builder.extension(axum::extract::ConnectInfo(std::net::SocketAddr::from((
            [127, 0, 0, 1],
            0,
        ))));
        let req = match body {
            Some(v) => builder
                .header("content-type", "application/json")
                .body(Body::from(serde_json::to_vec(&v).unwrap()))
                .unwrap(),
            None => builder.body(Body::empty()).unwrap(),
        };
        let resp = crate::api::router()
            .with_state(state.clone())
            .oneshot(req)
            .await
            .unwrap();
        let status = resp.status();
        let headers = resp.headers().clone();
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        let json = if bytes.is_empty() {
            serde_json::Value::Null
        } else {
            serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null)
        };
        (status, headers, json)
    }

    fn session_cookie_from(headers: &HeaderMap) -> Option<String> {
        headers
            .get_all(axum::http::header::SET_COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .find(|v| v.starts_with("cocktail_token="))
            .map(str::to_string)
    }

    /// Bearer 头简写，供 `request_with_headers` 调用。
    fn bearer(token: &str) -> [(&'static str, String); 1] {
        [("Authorization", format!("Bearer {token}"))]
    }

    #[tokio::test]
    async fn setup_then_login_me_logout() {
        let (tmp, state) = setup_state().await;
        let _ = &tmp;
        // setup creates super-admin and returns a session
        let (s, v) = request(
            &state,
            "POST",
            "/api/v1/setup",
            None,
            Some(serde_json::json!({
                "username": "rootadmin",
                "password": "S3cretPass!123",
            })),
        )
        .await;
        assert_eq!(s, StatusCode::OK);
        let token = v["token"].as_str().unwrap().to_string();
        assert_eq!(v["role"], "superadmin");
        assert_eq!(v["username"], "rootadmin");

        // me with the token
        let (s, v) = request(&state, "GET", "/api/v1/auth/me", Some(&token), None).await;
        assert_eq!(s, StatusCode::OK);
        assert_eq!(v["username"], "rootadmin");

        // logout kills the session
        let (s, _) = request(&state, "POST", "/api/v1/auth/logout", Some(&token), None).await;
        assert_eq!(s, StatusCode::NO_CONTENT);
        let (s, _) = request(&state, "GET", "/api/v1/auth/me", Some(&token), None).await;
        assert_eq!(s, StatusCode::UNAUTHORIZED);
    }

    /// D-01：登录成功必须下发 HttpOnly + SameSite=Strict 的会话 Cookie，
    /// 同时保留 JSON token 以兼容脚本/机器调用。
    #[tokio::test]
    async fn login_sets_httponly_samesite_cookie_and_logout_clears_it() {
        let (tmp, state) = setup_state().await;
        let _ = &tmp;
        let (s, _, _) = request_with_headers(
            &state,
            "POST",
            "/api/v1/setup",
            &[],
            Some(serde_json::json!({
                "username": "rootadmin",
                "password": "S3cretPass!123",
            })),
        )
        .await;
        assert_eq!(s, StatusCode::OK);

        let (s, headers, v) = request_with_headers(
            &state,
            "POST",
            "/api/v1/auth/login",
            &[],
            Some(serde_json::json!({
                "username": "rootadmin",
                "password": "S3cretPass!123",
            })),
        )
        .await;
        assert_eq!(s, StatusCode::OK);
        let token = v["token"].as_str().expect("json token kept").to_string();
        let cookie = session_cookie_from(&headers).expect("Set-Cookie cocktail_token");
        assert!(
            cookie.contains("HttpOnly"),
            "cookie must be HttpOnly: {cookie}"
        );
        assert!(
            cookie.contains("SameSite=Strict"),
            "cookie must be SameSite=Strict: {cookie}"
        );
        assert!(
            cookie.contains("Max-Age=1036800"),
            "cookie max-age should match session ttl: {cookie}"
        );

        let (s, headers, _) = request_with_headers(
            &state,
            "POST",
            "/api/v1/auth/logout",
            &[("Authorization", format!("Bearer {token}"))],
            None,
        )
        .await;
        assert_eq!(s, StatusCode::NO_CONTENT);
        let cleared = session_cookie_from(&headers).expect("logout must clear cookie");
        assert!(
            cleared.contains("Max-Age=0"),
            "cookie must be cleared: {cleared}"
        );
    }

    /// D-02：关闭 2FA 需要当前密码 + TOTP，缺少任一项都必须被拒绝。
    #[tokio::test]
    async fn totp_disable_requires_password_and_totp() {
        let (tmp, state) = setup_state().await;
        let _ = &tmp;
        let (s, _, v) = request_with_headers(
            &state,
            "POST",
            "/api/v1/setup",
            &[],
            Some(serde_json::json!({
                "username": "rootadmin",
                "password": "S3cretPass!123",
            })),
        )
        .await;
        assert_eq!(s, StatusCode::OK);
        let token = v["token"].as_str().unwrap().to_string();

        // 缺密码：请求体反序列化失败（4xx），绝不允许关闭。
        let (s, _, _) = request_with_headers(
            &state,
            "POST",
            "/api/v1/auth/2fa/disable",
            &bearer(&token),
            Some(serde_json::json!({ "code": 123456 })),
        )
        .await;
        assert!(
            s.is_client_error(),
            "missing password must be rejected, got {s}"
        );

        // 密码错误（此时 2FA 未启用）：先败在密码校验。
        let (s, _, _) = request_with_headers(
            &state,
            "POST",
            "/api/v1/auth/2fa/disable",
            &bearer(&token),
            Some(serde_json::json!({ "password": "WrongPass!123", "code": 123456 })),
        )
        .await;
        assert_eq!(s, StatusCode::UNAUTHORIZED);

        // 启用 2FA，拿到真实 TOTP
        let previous_device = {
            let conn = state.db.get().unwrap();
            let admin = crate::db::superadmin(&conn).unwrap().unwrap();
            crate::auth::create_session(&conn, &admin).unwrap().0
        };
        let (s, _, v) = request_with_headers(
            &state,
            "POST",
            "/api/v1/auth/2fa/setup",
            &bearer(&token),
            None,
        )
        .await;
        assert_eq!(s, StatusCode::OK);
        let secret = v["secret"].as_str().expect("secret").to_string();
        let code = crate::totp::totp_code(&secret, 30).expect("totp code");
        let (s, _, v) = request_with_headers(
            &state,
            "POST",
            "/api/v1/auth/2fa/verify",
            &bearer(&token),
            Some(serde_json::json!({ "code": code })),
        )
        .await;
        assert_eq!(s, StatusCode::OK, "2fa verify failed: {v}");
        assert!(
            crate::db::session_lookup(&state.db.get().unwrap(), &previous_device)
                .unwrap()
                .is_none()
        );

        // 已启用后不得用现存会话静默换绑认证器；旧密钥必须继续有效。
        let (s, _, v) = request_with_headers(
            &state,
            "POST",
            "/api/v1/auth/2fa/setup",
            &bearer(&token),
            None,
        )
        .await;
        assert_eq!(
            s,
            StatusCode::BAD_REQUEST,
            "re-enrolling an enabled 2FA secret must be rejected: {v}"
        );
        let (s, _, v) = request_with_headers(
            &state,
            "POST",
            "/api/v1/auth/login",
            &[],
            Some(serde_json::json!({
                "username": "rootadmin",
                "password": "S3cretPass!123",
                "totp_code": code,
            })),
        )
        .await;
        assert_eq!(
            s,
            StatusCode::OK,
            "existing TOTP secret must remain valid: {v}"
        );
        let second_device = v["token"].as_str().unwrap().to_owned();

        // 正确 TOTP + 错误密码：拒绝
        let (s, _, _) = request_with_headers(
            &state,
            "POST",
            "/api/v1/auth/2fa/disable",
            &bearer(&token),
            Some(serde_json::json!({ "password": "WrongPass!123", "code": code })),
        )
        .await;
        assert_eq!(s, StatusCode::UNAUTHORIZED);

        // 正确密码 + 错误 TOTP：拒绝
        let wrong_code = (code + 1) % 1_000_000;
        let (s, _, _) = request_with_headers(
            &state,
            "POST",
            "/api/v1/auth/2fa/disable",
            &bearer(&token),
            Some(serde_json::json!({ "password": "S3cretPass!123", "code": wrong_code })),
        )
        .await;
        assert_eq!(s, StatusCode::UNAUTHORIZED);

        // 失败尝试不得关闭 2FA
        let (s, v) = request(&state, "GET", "/api/v1/auth/2fa/status", Some(&token), None).await;
        assert_eq!(s, StatusCode::OK);
        assert_eq!(
            v["enabled"], true,
            "2FA must stay enabled after failed attempts"
        );

        // 双因子都正确才允许关闭
        assert!(
            crate::db::session_lookup(&state.db.get().unwrap(), &second_device)
                .unwrap()
                .is_some()
        );
        let (s, v) = request(
            &state,
            "POST",
            "/api/v1/auth/2fa/disable",
            Some(&token),
            Some(serde_json::json!({ "password": "S3cretPass!123", "code": code })),
        )
        .await;
        assert_eq!(s, StatusCode::OK);
        assert_eq!(v["ok"], true);
        let (_, v) = request(&state, "GET", "/api/v1/auth/2fa/status", Some(&token), None).await;
        assert_eq!(v["enabled"], false);
        assert!(
            crate::db::session_lookup(&state.db.get().unwrap(), &second_device)
                .unwrap()
                .is_none()
        );
    }

    #[tokio::test]
    async fn password_rotation_revokes_old_sessions_and_rejects_stale_credentials() {
        let (_tmp, state) = setup_state().await;
        let old = super::super::testutil::setup_and_login(&state).await;
        let (admin, other) = {
            let conn = state.db.get().unwrap();
            let admin = crate::db::superadmin(&conn).unwrap().unwrap();
            let (other, _) = crate::auth::create_session(&conn, &admin).unwrap();
            (admin, other)
        };
        let (s, headers, v) = request_with_headers(
            &state, "PUT", "/api/v1/auth/password", &bearer(&old),
            Some(serde_json::json!({"current_password":"S3cretPass!123","new_password":"Changed!Pass123"})),
        ).await;
        assert_eq!(s, StatusCode::OK, "{v}");
        let fresh = v["token"].as_str().unwrap();
        assert!(
            session_cookie_from(&headers)
                .unwrap()
                .starts_with(&format!("cocktail_token={fresh};"))
        );
        let conn = state.db.get().unwrap();
        for token in [&old, &other] {
            assert!(crate::db::session_lookup(&conn, token).unwrap().is_none());
        }
        assert!(crate::db::session_lookup(&conn, fresh).unwrap().is_some());
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .unwrap();
        assert!(crate::db::replace_password(&tx, &admin, "stale").is_err());
    }

    #[tokio::test]
    async fn failed_revocation_rolls_back_password_and_allows_logout_retry() {
        let (_tmp, state) = setup_state().await;
        let token = super::super::testutil::setup_and_login(&state).await;
        let original = {
            let conn = state.db.get().unwrap();
            conn.execute_batch(
                "CREATE TRIGGER block_delete BEFORE DELETE ON sessions
                BEGIN SELECT RAISE(ABORT, 'internal-test-detail'); END;",
            )
            .unwrap();
            crate::db::superadmin(&conn).unwrap().unwrap().password_hash
        };
        for (method, uri, body) in [
            (
                "PUT",
                "/api/v1/auth/password",
                Some(serde_json::json!({
                    "current_password":"S3cretPass!123","new_password":"Changed!Pass123"
                })),
            ),
            ("POST", "/api/v1/auth/logout", None),
        ] {
            let (s, headers, v) =
                request_with_headers(&state, method, uri, &bearer(&token), body).await;
            assert_eq!(s, StatusCode::SERVICE_UNAVAILABLE, "{v}");
            assert!(session_cookie_from(&headers).is_none());
            assert!(!v.to_string().contains("internal-test-detail"));
        }
        {
            let conn = state.db.get().unwrap();
            assert_eq!(
                crate::db::superadmin(&conn).unwrap().unwrap().password_hash,
                original
            );
            assert!(crate::db::session_lookup(&conn, &token).unwrap().is_some());
            conn.execute_batch("DROP TRIGGER block_delete").unwrap();
        }
        let (s, _) = request(&state, "POST", "/api/v1/auth/logout", Some(&token), None).await;
        assert_eq!(s, StatusCode::NO_CONTENT);
    }

    #[tokio::test]
    async fn login_payload_is_bounded_and_unknown_names_do_not_fill_account_locks() {
        let (_tmp, state) = setup_state().await;
        super::super::testutil::setup_and_login(&state).await;
        let _busy = state.login_workers.acquire_many(4).await.unwrap();
        let (s, _) = request(
            &state,
            "POST",
            "/api/v1/auth/login",
            None,
            Some(serde_json::json!({"username":"rootadmin","password":"S3cretPass!123"})),
        )
        .await;
        assert_eq!(s, StatusCode::TOO_MANY_REQUESTS);
        for (name, status) in [
            ("x".repeat(5000), StatusCode::PAYLOAD_TOO_LARGE),
            ("x".repeat(33), StatusCode::UNAUTHORIZED),
            ("unknown_name".into(), StatusCode::UNAUTHORIZED),
        ] {
            let (s, _) = request(
                &state,
                "POST",
                "/api/v1/auth/login",
                None,
                Some(serde_json::json!({"username":name,"password":"test-password"})),
            )
            .await;
            assert_eq!(s, status);
        }
        let conn = state.db.get().unwrap();
        let count: i64 = conn
            .query_row("SELECT COUNT(*) FROM login_attempts", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, 0);
    }

    #[tokio::test]
    async fn login_with_wrong_password_rejected() {
        let (tmp, state) = setup_state().await;
        let _ = &tmp;
        let (s, _) = request(
            &state,
            "POST",
            "/api/v1/setup",
            None,
            Some(serde_json::json!({
                "username": "rootadmin",
                "password": "S3cretPass!123",
            })),
        )
        .await;
        assert_eq!(s, StatusCode::OK);

        let (s, v) = request(
            &state,
            "POST",
            "/api/v1/auth/login",
            None,
            Some(serde_json::json!({
                "username": "rootadmin",
                "password": "wrong-password",
            })),
        )
        .await;
        assert_eq!(s, StatusCode::UNAUTHORIZED);
        assert!(v["error"].as_str().is_some());
    }

    #[tokio::test]
    async fn setup_rejects_short_password() {
        let (tmp, state) = setup_state().await;
        let _ = &tmp;
        let (s, _) = request(
            &state,
            "POST",
            "/api/v1/setup",
            None,
            Some(serde_json::json!({
                "username": "rootadmin",
                "password": "123",
            })),
        )
        .await;
        assert_eq!(s, StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn setup_twice_conflicts() {
        let (tmp, state) = setup_state().await;
        let _ = &tmp;
        let body = serde_json::json!({
            "username": "rootadmin",
            "password": "S3cretPass!123",
        });
        let (s, _) = request(&state, "POST", "/api/v1/setup", None, Some(body.clone())).await;
        assert_eq!(s, StatusCode::OK);
        let (s, _) = request(&state, "POST", "/api/v1/setup", None, Some(body)).await;
        assert_eq!(s, StatusCode::CONFLICT);
    }
}
