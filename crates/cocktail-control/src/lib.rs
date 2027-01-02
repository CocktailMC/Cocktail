pub mod agent_runtime;
mod api;
mod auth;
mod automations;
mod cluster;
mod community;
pub mod crypto;
mod db;
mod db_backend;
mod db_config;
mod hardening;
mod hostnet;
mod http;
mod init_client;
mod instance;
mod java;
mod jobs;
mod netops;
mod ops;
mod platform;
mod plugin_bridge;
#[cfg(test)]
mod plugins;
mod proto;
mod qqbot;
mod rcon;
mod release_check;
mod runtime_host;
pub mod secrets;
mod sevenz;
mod state;
mod stdin_bridge;
mod supervisor;
mod totp;
mod tutorials;
mod unit_driver;
mod units;
mod util;
mod wincompat;
mod winnet;

pub use stdin_bridge::run_stdin_bridge;

use crate::db::TryConn;
use crate::state::{AppState, SharedState};
use axum::Json;
use axum::Router;
use axum::body::Body;
use axum::extract::{DefaultBodyLimit, State};
use axum::http::{Request, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use serde_json::json;
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tower_http::cors::CorsLayer;
use tower_http::trace::TraceLayer;
use tracing_subscriber::EnvFilter;

const MAX_BODY_BYTES: usize = 8 * 1024 * 1024;

/// 通用本地服务管理器：托管 cocktail-init 等本地子进程。
pub(crate) static SERVICE_SUPERVISOR: OnceLock<Arc<supervisor::ServiceSupervisor>> =
    OnceLock::new();

/// 托管服务名：cocktail-init。
pub(crate) const INIT_SERVICE: &str = "cocktail-init";

/// 调一个 cocktail-init RPC。失败（init 未启动 / IPC 失败 / RPC error / 正在重启）
/// 时返回 Err，调用方决定是否 fallback 到本地实现。
///
/// 全程用统一格式的实时行记录：进入 `request.running`，返回 `request.completed`，
/// 失败 `request.failed`，耗时超 5s 追加一条 `request.slow`。
///
/// 测试构建下（无 init 子进程）退化为进程内直接 dispatch
/// [`cocktail_init::build_server`] 的同一份 handler，保证测试与子进程模式行为一致。
/// TODO 阶段 3：生产侧的本地 fallback（单进程老部署）仍待实现。
pub(crate) async fn init_call<P: serde::Serialize>(
    method: &str,
    params: P,
) -> anyhow::Result<serde_json::Value> {
    use cocktail_shared::logfmt::{Badge, human_duration};
    use cocktail_shared::logging::{LiveLine, emit};

    // RPC 序号，便于在并发日志里区分同名方法调用。
    static RPC_SEQ: AtomicU64 = AtomicU64::new(1);
    let id = RPC_SEQ.fetch_add(1, Ordering::Relaxed);

    let started = std::time::Instant::now();
    let live = LiveLine::begin(
        "cocktail-rpc",
        "request.running",
        vec![
            ("id".to_string(), id.to_string()),
            ("method".to_string(), method.to_string()),
        ],
    );

    let result = if let Some(client) = crate::runtime_host::current_client().await {
        client
            .call(method, params)
            .await
            .map_err(|e| anyhow::anyhow!("runtime RPC {method} failed: {e}"))
    } else if let Some(sup) = SERVICE_SUPERVISOR.get() {
        sup.ipc_call(INIT_SERVICE, method, params)
            .await
            .map_err(|e| anyhow::anyhow!("init RPC {method} failed: {e}"))
    } else {
        // 无托管 init 子进程：测试构建走进程内同一份 handler，生产构建报错。
        #[cfg(test)]
        let out = inproc_init_call(method, &params).await;
        #[cfg(not(test))]
        let out: anyhow::Result<serde_json::Value> = {
            let _ = &params;
            Err(anyhow::anyhow!(
                "cocktail-init/runtime not available (no supervisor or detached manager)"
            ))
        };
        out
    };

    match result {
        Ok(v) => {
            let dur = started.elapsed();
            live.done(
                "request.completed",
                vec![
                    ("id".to_string(), id.to_string()),
                    ("method".to_string(), method.to_string()),
                    ("duration".to_string(), human_duration(dur)),
                ],
            );
            if dur > std::time::Duration::from_secs(5) {
                emit(
                    Badge::Warn,
                    "cocktail-rpc",
                    "request.slow",
                    vec![
                        ("method".to_string(), method.to_string()),
                        ("duration".to_string(), human_duration(dur)),
                    ],
                );
            }
            Ok(v)
        }
        Err(e) => {
            live.fail("request.failed", &format!("{e}"));
            Err(e)
        }
    }
}

/// 测试环境兜底：init 子进程未托管时，进程内直接跑 [`cocktail_init::build_server`]
/// 的同一份 handler，保证测试覆盖的是真实实现而非替身。
#[cfg(test)]
async fn inproc_init_call<P: serde::Serialize>(
    method: &str,
    params: &P,
) -> anyhow::Result<serde_json::Value> {
    let value = serde_json::to_value(params).unwrap_or(serde_json::Value::Null);
    let server = cocktail_init::build_server();
    server
        .call(method, value)
        .await
        .map_err(|e| anyhow::anyhow!("in-process init {method} failed: {}", e.message))
}

/// Start only the signed init from this installation.
async fn try_spawn_init() -> anyhow::Result<()> {
    use crate::supervisor::{
        PermissionBoundary, ResourceLimits, RestartPolicy, ServiceSpec, Transport,
    };
    let program = cocktail_shared::signing::bundle()?.program(INIT_SERVICE)?;
    let allowed_bin_roots = vec![
        program
            .parent()
            .expect("signed bin directory")
            .to_path_buf(),
    ];

    let spec = ServiceSpec {
        name: INIT_SERVICE.to_string(),
        program,
        args: Vec::new(),
        cwd: None,
        env: Vec::new(),
        transport: Transport::Ipc,
        depends_on: Vec::new(),
        restart: RestartPolicy::OnFailure {
            max_attempts: 5,
            backoff_ms: 1000,
            max_backoff_ms: 30000,
        },
        limits: ResourceLimits::default(),
        boundary: PermissionBoundary {
            allowed_bin_roots,
            allowed_workdir_roots: Vec::new(),
            // 剔除敏感变量，避免子进程继承 control 的密钥
            env_denylist: vec![
                "COCKTAIL_MASTER_KEY".to_string(),
                "COCKTAIL_INIT_KEY".to_string(),
            ],
        },
        log_dir: None,
        log_max_bytes: 8 * 1024 * 1024,
        log_keep: 3,
        stop_timeout: Duration::from_secs(15),
    };

    let sup = supervisor::ServiceSupervisor::new();
    sup.register(spec)
        .await
        .map_err(|e| anyhow::anyhow!("register cocktail-init: {e}"))?;
    // 存入全局，供 init_call 与 watcher / monitor 任务使用（Weak 升级）。
    let _ = SERVICE_SUPERVISOR.set(Arc::clone(&sup));
    sup.start(INIT_SERVICE)
        .await
        .map_err(|e| anyhow::anyhow!("start cocktail-init: {e}"))?;

    let key = sup.ipc_get_master_key(INIT_SERVICE).await?;
    anyhow::ensure!(key.len() == 32, "cocktail-init returned invalid master key");
    crate::secrets::set_init_key(key);
    Ok(())
}

/// graceful shutdown：按依赖反向序停止所有托管服务（cocktail-init 关闭 stdin
/// 触发 EOF 自然退出）。由 run_plane 的 signal handler 在 axum::serve 退出后调用。
async fn shutdown_init() {
    if runtime_host::active() {
        // D1：control 退出不停止 manager，Unit 继续运行。
        // 显式停止使用 `cocktail-control stop-runtime`。
        tracing::info!("control stopping; detached runtime manager left running");
        return;
    }
    if let Some(sup) = SERVICE_SUPERVISOR.get() {
        sup.shutdown_all().await;
    }
}

/// 显式停止 detached runtime manager（`cocktail-control stop-runtime`）。
pub async fn stop_runtime() -> anyhow::Result<()> {
    runtime_host::stop_manager().await
}

/// 消费 cocktail-init 推送的 Event：按统一日志格式打点，并把可映射的事件
/// 投递进实例事件总线（前端 `/api/v1/events/ws` 会转发 `InstanceEvent`）。
///
/// 订阅与一次 spawn 绑定：init respawn 后旧 broadcast channel 关闭，本任务
/// 自动重新订阅（按 client 生命周期重建）。
fn spawn_init_event_consumer(state: SharedState) {
    let Some(sup) = SERVICE_SUPERVISOR.get().cloned() else {
        tracing::warn!("init event consumer not started: supervisor unavailable");
        return;
    };
    tokio::spawn(async move {
        loop {
            let Some(mut rx) = sup.subscribe_events(INIT_SERVICE).await else {
                // init 未运行（未启动 / 正在重启）：稍后重试订阅。
                tokio::time::sleep(Duration::from_millis(500)).await;
                continue;
            };
            let mut milestones = TransferMilestones::default();
            // channel 关闭（init 停止/重启）或 lagged 时退出内层循环并重订阅。
            loop {
                let ev = match rx.recv().await {
                    Ok(ev) => ev,
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(n)) => {
                        tracing::warn!(n, "init event consumer lagged");
                        continue;
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                };
                handle_runtime_event(&state, &ev, &mut milestones);
            }
        }
    });
}

/// detached manager 的事件消费：连接断开后重新取 client 并重订阅。
fn spawn_detached_event_consumer(state: SharedState) {
    tokio::spawn(async move {
        loop {
            let Some(client) = crate::runtime_host::current_client().await else {
                tokio::time::sleep(Duration::from_millis(500)).await;
                continue;
            };
            let mut milestones = TransferMilestones::default();
            let mut rx = client.subscribe_events();
            loop {
                tokio::select! {
                    received = rx.recv() => match received {
                        Ok(ev) => handle_runtime_event(&state, &ev, &mut milestones),
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(n)) => {
                            tracing::warn!(n, "runtime event consumer lagged");
                            continue;
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                    },
                    _ = client.closed() => break,
                }
            }
        }
    });
}

// Scoped to one subscription. Bound stale records if a terminal event is lost.
#[derive(Default)]
struct TransferMilestones(std::collections::HashMap<String, u8>);

impl TransferMilestones {
    fn advance(&mut self, id: &str, pct: Option<f32>) -> bool {
        let Some(pct) = pct else { return false };
        let bucket = (pct / 25.0) as u8;
        if !(1..=3).contains(&bucket) || self.0.get(id).copied().unwrap_or_default() >= bucket {
            return false;
        }
        if self.0.len() >= 1024 && !self.0.contains_key(id) {
            return false;
        }
        self.0.insert(id.into(), bucket);
        true
    }
}

fn handle_runtime_event(
    state: &SharedState,
    ev: &cocktail_shared::proto::Event,
    milestones: &mut TransferMilestones,
) {
    if ev.method == cocktail_shared::runtime::INSTANCE_EVENT {
        return;
    }
    if let Some(ie) = map_init_event(ev) {
        if let instance::InstanceEvent::DownloadProgress {
            id,
            received,
            total,
            pct,
            ..
        } = &ie
        {
            let method = ev.method.as_str();
            if !method.ends_with(".progress") {
                milestones.0.remove(id);
            }
            match method {
                "download.progress" | "extract.progress" if milestones.advance(id, *pct) => {
                    tracing::info!(method, %id, received, ?total, ?pct, "transfer.milestone");
                }
                "download.progress" | "extract.progress" => {
                    tracing::debug!(method, %id, received, ?total, ?pct, "transfer.progress");
                }
                "download.failed" | "extract.failed" => {
                    tracing::warn!(method, %id, received, ?total, "transfer.failed");
                }
                _ => tracing::info!(method, %id, received, ?total, "transfer.lifecycle"),
            }
        }
        state.publish(ie);
    } else {
        tracing::debug!(method = %ev.method, "event.received");
    }
}

/// 把 init 推送的 Event 映射到实例事件总线上的 `InstanceEvent`。
///
/// 下载与解压共用 DownloadProgress；新事件保留 Transfer ID，兼容旧下载事件。
fn map_init_event(ev: &cocktail_shared::proto::Event) -> Option<crate::instance::InstanceEvent> {
    use crate::instance::InstanceEvent;
    let phase = match ev.method.as_str() {
        "download.started" | "download.progress" => "download",
        "extract.started" | "extract.progress" => "extract",
        "download.completed" | "extract.completed" => "done",
        "download.failed" | "extract.failed" => "failed",
        _ => return None,
    };
    let p = &ev.params;
    if let Ok(progress) =
        serde_json::from_value::<cocktail_shared::progress::ProgressEvent>(p.clone())
    {
        let stage = match progress.stage.as_deref() {
            Some("nested") => Some("展开嵌套压缩包"),
            Some("validate") => Some("整理并校验目录"),
            Some("merge") => Some("写入实例目录"),
            _ => None,
        };
        let label = if phase == "extract" {
            stage
                .map(|stage| format!("{} · {stage}", progress.transfer.label))
                .unwrap_or_else(|| progress.transfer.label.clone())
        } else {
            progress.transfer.label.clone()
        };
        let pct = if phase == "done" {
            Some(100.0)
        } else {
            progress.total.filter(|total| *total > 0).map(|total| {
                ((progress.received as f64 / total as f64) * 100.0).clamp(0.0, 100.0) as f32
            })
        };
        return Some(InstanceEvent::DownloadProgress {
            id: progress.transfer.id,
            label,
            phase: phase.into(),
            received: progress.received,
            total: progress.total,
            pct,
        });
    }
    // Legacy init builds did not carry an operation ID; retain their download mapping.
    if ev.method.starts_with("extract.") {
        return None;
    }
    let url = p.get("url").and_then(|v| v.as_str()).unwrap_or("");
    let dest = p.get("dest").and_then(|v| v.as_str()).unwrap_or("");
    let received = p
        .get("received")
        .and_then(|v| v.as_u64())
        .or_else(|| p.get("bytes").and_then(|v| v.as_u64()))
        .unwrap_or(0);
    let total = p.get("total").and_then(|v| v.as_u64());
    let pct = if phase == "done" {
        Some(100.0)
    } else {
        total
            .filter(|t| *t > 0)
            .map(|t| ((received as f64 / t as f64) * 100.0).clamp(0.0, 100.0) as f32)
    };
    Some(InstanceEvent::DownloadProgress {
        id: if url.is_empty() {
            "init".to_string()
        } else {
            url.to_string()
        },
        label: if dest.is_empty() {
            url.to_string()
        } else {
            dest.to_string()
        },
        phase: phase.to_string(),
        received,
        total,
        pct,
    })
}

/// 等待 shutdown 信号（Ctrl+C / SIGTERM）。返回 () 后 axum::serve
/// 进入 graceful shutdown：停止接受新连接，等待 in-flight 请求完成。
async fn shutdown_signal() {
    let ctrl_c = async {
        tokio::signal::ctrl_c()
            .await
            .unwrap_or_else(|e| tracing::warn!(error = %e, "ctrl_c signal handler error"));
    };

    #[cfg(unix)]
    let terminate = async {
        use tokio::signal::unix::{SignalKind, signal};
        match signal(SignalKind::terminate()) {
            Ok(mut s) => {
                s.recv().await;
            }
            Err(e) => {
                tracing::warn!(error = %e, "failed to install SIGTERM handler");
                // 没有 SIGTERM 时永远等不到，让 ctrl_c 主导
                std::future::pending::<()>().await;
            }
        }
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => tracing::info!("received Ctrl+C, initiating graceful shutdown"),
        _ = terminate => tracing::info!("received SIGTERM, initiating graceful shutdown"),
    }
}

pub fn run_reset_password() -> anyhow::Result<()> {
    let conn = db::open()?;
    let admin = db::superadmin(&conn)?
        .ok_or_else(|| anyhow::anyhow!("尚未初始化,请先启动控制面完成 setup"))?;

    println!("正在重置 super-admin [{}] 的密码", admin.username);
    println!("提示:密码在终端会明文显示,请确保周围无人窥屏。");

    let password = read_password_line("新密码(至少 8 位):")?;
    auth::validate_password(&password).map_err(|e| anyhow::anyhow!("密码不符合要求: {e}"))?;

    let confirm = read_password_line("再次输入新密码:")?;
    if password != confirm {
        anyhow::bail!("两次输入不一致,已取消");
    }

    let hash = auth::hash_password(&password)?;
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    db::replace_password(&tx, &admin, &hash)?;
    tx.commit()?;

    util::audit(
        "auth.reset_password",
        None,
        json!({ "username": admin.username }),
        "cli",
    );

    println!(
        "\n✓ 用户 [{}] 的密码已重置,可使用新密码登录控制面",
        admin.username
    );
    Ok(())
}

fn read_password_line(prompt: &str) -> anyhow::Result<String> {
    use std::io::{self, Write};
    print!("{prompt}");
    io::stdout().flush()?;
    let mut buf = String::new();
    io::stdin().read_line(&mut buf)?;
    Ok(buf.trim().to_string())
}

pub async fn run_plane() -> anyhow::Result<()> {
    crate::wincompat::enable_utf8_console();
    tracing_subscriber::fmt()
        .with_writer(cocktail_shared::logging::LogWriter::default)
        .event_format(cocktail_shared::logging::CocktailFormat)
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new("cocktail_control=info,tower_http=info")),
        )
        .init();

    crate::plugin_bridge::validate_signed_plugins()?;
    crate::db::check_legacy_data_layout()?;
    let state = Arc::new(AppState::try_new()?);
    crate::util::migrate_audit_jsonl();

    let detached = runtime_host::enabled();
    if detached {
        runtime_host::start().await?;
    } else {
        try_spawn_init().await?;
    }

    state.spawn_event_applier();
    // 消费 runtime→control 的事件推送（log 打点 + 映射进实例事件总线）。
    if detached {
        spawn_detached_event_consumer(Arc::clone(&state));
    } else {
        spawn_init_event_consumer(Arc::clone(&state));
    }
    instance::reattach_running(&state).await;
    jobs::recover(&state).await;
    state.spawn_scheduler();
    state.spawn_reconciler();
    crate::ops::spawn(&state);

    let api = api_router(Arc::clone(&state));
    let _ = state.plane.set(api.clone());

    crate::plugin_bridge::spawn_event_forwarder(&state);
    crate::plugin_bridge::maybe_autostart(&state);

    let app = Router::new()
        .merge(api)
        .fallback(axum::routing::get(signed_web));
    tracing::info!("serving admin UI from verified component bundle");

    // 安全响应头与 CORS 必须在挂载静态站点 fallback 之后再套上：axum 的 layer
    // 只包裹套用当时已有的路由，先 layer 再 fallback_service 会让 `/`、静态资源
    // 等 fallback 响应完全缺少 CSP / X-Frame-Options / nosniff。
    let app = app
        .layer(
            CorsLayer::new()
                .allow_origin(cors_origins())
                .allow_methods([
                    axum::http::Method::GET,
                    axum::http::Method::POST,
                    axum::http::Method::PUT,
                    axum::http::Method::DELETE,
                    axum::http::Method::OPTIONS,
                ])
                .allow_headers([
                    axum::http::header::AUTHORIZATION,
                    axum::http::header::CONTENT_TYPE,
                    axum::http::HeaderName::from_static("x-cocktail-csrf"),
                ])
                .allow_credentials(true),
        )
        .layer(axum::middleware::from_fn(apply_security_headers))
        // Never include query credentials or dynamic path segments in HTTP spans.
        .layer(
            TraceLayer::new_for_http().make_span_with(|req: &Request<Body>| {
                let route = req
                    .extensions()
                    .get::<axum::extract::MatchedPath>()
                    .map_or("fallback", |path| path.as_str());
                tracing::debug_span!("request", method = %req.method(), route)
            }),
        );

    let addr: SocketAddr = state.bind.parse()?;
    if !addr.ip().is_loopback() {
        tracing::warn!(
            %addr,
            "控制面板监听非环回地址。HTTP 明文 + 默认凭据传输不安全：\
             请在前端部署 TLS 反代（如 Caddy/Nginx），或显式设置 COCKTAIL_BIND=127.0.0.1:11011"
        );
    }
    let listener = tokio::net::TcpListener::bind(addr).await?;
    let addr = listener.local_addr()?;
    tracing::info!(%addr, version = env!("CARGO_PKG_VERSION"), "Cocktail Manager control plane listening");
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown_signal())
    .await?;
    // 通知 init 子进程退出（关闭 stdin pipe，init 端 reader EOF 自然退出）
    shutdown_init().await;
    Ok(())
}

async fn signed_web(uri: axum::http::Uri) -> Response {
    let Ok(bundle) = cocktail_shared::signing::bundle() else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let path = uri.path().trim_start_matches('/');
    let (name, data) = match bundle.web(path) {
        Some(file) => (path, file),
        None => (
            "index.html",
            bundle.web("index.html").expect("verified index"),
        ),
    };
    let mime = mime_guess::from_path(name).first_or_octet_stream();
    ([(axum::http::header::CONTENT_TYPE, mime.to_string())], data).into_response()
}

/// 构建带认证中间件的 API Router。抽成函数以便测试用真实的
/// auth_middleware（含插件 Token 降权/路径白名单）发起请求。
fn api_router(state: SharedState) -> Router {
    api::router()
        .layer(DefaultBodyLimit::max(MAX_BODY_BYTES))
        .layer(middleware::from_fn_with_state(
            Arc::clone(&state),
            auth_middleware,
        ))
        .with_state(state)
}

fn required_perm(method: &axum::http::Method, path: &str) -> &'static str {
    let read = matches!(*method, axum::http::Method::GET | axum::http::Method::HEAD);
    // These handlers operate only on the authenticated account. Session and
    // CSRF checks still run, and changing a password requires the old password.
    if matches!(
        (method, path),
        (&axum::http::Method::POST, "/api/v1/auth/logout")
            | (&axum::http::Method::PUT, "/api/v1/auth/password")
    ) {
        return "view";
    }
    if path.starts_with("/api/v1/system/units") {
        if read {
            return "view";
        }
        if path.ends_with("/activate") {
            return "start";
        }
        if path.ends_with("/deactivate") {
            return "stop";
        }
        return "settings";
    }
    if path.starts_with("/api/v1/system") {
        // P1 复用现有权限：读走 view，写（取消）走 settings。
        return if read { "view" } else { "settings" };
    }
    if path.starts_with("/api/v1/bans") {
        if read {
            return "players";
        }
        return if path.ends_with("/players") {
            "players.ban"
        } else if *method == axum::http::Method::DELETE {
            "players.pardon"
        } else {
            "players.ban"
        };
    }
    if path.starts_with("/api/v1/tickets") {
        return if read { "players" } else { "players" };
    }
    if path.starts_with("/api/v1/player-actions") {
        return "players";
    }
    if path.starts_with("/api/v1/leaderboard") || path.starts_with("/api/v1/profiles") {
        return "players";
    }
    if path.starts_with("/api/v1/users") {
        return "users";
    }
    if path.starts_with("/api/v1/nodes") {
        return if read { "nodes" } else { "nodes.manage" };
    }
    if path.starts_with("/api/v1/netops") || path.starts_with("/api/v1/network") {
        return if read { "netops.view" } else { "netops.write" };
    }
    if path.starts_with("/api/v1/auth/2fa") {
        return if read { "view" } else { "2fa.manage" };
    }
    if path.starts_with("/api/v1/audit")
        || path.starts_with("/api/v1/settings")
        || path.starts_with("/api/v1/extensions")
        || path.starts_with("/api/v1/ext/")
        || path.starts_with("/api/v1/java")
        || path.starts_with("/api/v1/docker")
        || path.starts_with("/api/v1/qqbot")
    {
        return if read { "view" } else { "settings" };
    }
    if path.starts_with("/api/v1/automations") || path.starts_with("/api/v1/schedules") {
        return if read { "view" } else { "automations" };
    }
    if path.starts_with("/api/v1/fleet") {
        return if read { "view" } else { "stop" };
    }
    if path.starts_with("/api/v1/cores") {
        return if read { "view" } else { "plugins.install" };
    }
    if path.starts_with("/api/v1/instances") {
        // 实例创建/更新/apply-spec 使用独立权限词 instances.manage：
        // 内置 GameOps 插件需要创建实例，但不应因此获得 settings
        // （删除实例、改设置等仍要求 settings，插件继续被拒）。
        if *method == axum::http::Method::POST && path == "/api/v1/instances" {
            return "instances.manage";
        }
        if *method == axum::http::Method::PUT {
            let rest = path.strip_prefix("/api/v1/instances/").unwrap_or_default();
            if !rest.is_empty() && !rest.contains('/') {
                return "instances.manage"; // PUT /instances/{id}
            }
            if path.ends_with("/spec") {
                return "instances.manage"; // PUT /instances/{id}/spec
            }
        }
        if path.ends_with("/start") {
            return "start";
        }
        if path.ends_with("/stop") || path.ends_with("/restart") {
            return "stop";
        }
        if path.contains("/files") {
            return if read { "files.read" } else { "files.write" };
        }
        // server.properties includes RCON credentials and is a file read.
        if path.ends_with("/properties") && read {
            return "files.read";
        }
        if path.contains("/plugins") {
            return if read { "plugins.read" } else { "plugins" };
        }
        if path.contains("/modrinth")
            || path.contains("/hangar")
            || path.contains("/spiget")
            || path.contains("/install")
            || path.contains("/startup-jar")
            || path.contains("/import-archive")
        {
            return if read { "view" } else { "plugins" };
        }
        if path.contains("/players/") {
            if path.ends_with("/detail") {
                return "players.detail";
            }
            if path.ends_with("/rcon") {
                return "rcon";
            }
            if path.ends_with("/kick") {
                return "players.kick";
            }
            if path.ends_with("/ban") {
                return "players.ban";
            }
            if path.ends_with("/pardon") {
                return "players.pardon";
            }
            if path.ends_with("/op") {
                return "players.op";
            }
            if path.ends_with("/deop") {
                return "players.deop";
            }
            if path.ends_with("/whitelist") || path.ends_with("/unwhitelist") {
                return "players.whitelist";
            }
            return if read { "view" } else { "players" };
        }
        if path.contains("/players") {
            return if read { "view" } else { "players" };
        }
        if path.contains("/rcon/") {
            if path.ends_with("/setup") {
                return "rcon.setup";
            }
            return "rcon";
        }
        if path.contains("/backups") || path.contains("/worlds") {
            return if read { "backups.read" } else { "backups" };
        }
        if path.contains("/command") || path.contains("/logs") {
            return if read { "view" } else { "console" };
        }
        return if read { "view" } else { "settings" };
    }
    if read { "view" } else { "settings" }
}

fn auth_database_unavailable(error: impl std::fmt::Display) -> Response {
    tracing::warn!(%error, "authentication database unavailable");
    (
        StatusCode::SERVICE_UNAVAILABLE,
        [("retry-after", "5")],
        Json(json!({"error": "数据库暂时不可用，请稍后重试", "code": "db_unavailable"})),
    )
        .into_response()
}

fn is_mutation(method: &axum::http::Method) -> bool {
    !matches!(
        *method,
        axum::http::Method::GET | axum::http::Method::HEAD | axum::http::Method::OPTIONS
    )
}

async fn auth_middleware(
    State(state): State<SharedState>,
    mut req: Request<Body>,
    next: Next,
) -> Response {
    let path = req.uri().path().to_string();
    if matches!(
        path.as_str(),
        "/api/v1/health"
            | "/api/v1/setup"
            | "/api/v1/setup/database/test"
            | "/api/v1/auth/login"
            | "/api/v1/agent/ws"
            | "/api/v1/update/status"
            | "/api/v1/update/assets"
            | "/api/v1/tutorials"
    ) {
        return next.run(req).await;
    }

    let conn = match state.db.try_conn() {
        Ok(conn) => conn,
        Err(e) => return auth_database_unavailable(e),
    };
    let owner = match crate::db::superadmin(&conn) {
        Ok(admin) => admin,
        Err(e) => return auth_database_unavailable(e),
    };
    let Some(owner) = owner else {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({
                "error": "需要先完成最高管理员初始化",
                "code": "setup_required"
            })),
        )
            .into_response();
    };

    let bearer = req
        .headers()
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(str::to_string);
    let cookie_token = req
        .headers()
        .get(axum::http::header::COOKIE)
        .and_then(|v| v.to_str().ok())
        .and_then(cookie_value);
    let query_token = if query_token_allowed(req.method(), req.uri().path()) {
        req.uri().query().and_then(|q| {
            q.split('&').find_map(|pair| {
                let mut kv = pair.splitn(2, '=');
                if kv.next() == Some("token") {
                    kv.next().map(percent_decode)
                } else {
                    None
                }
            })
        })
    } else {
        None
    };
    let token = match bearer.or(cookie_token).or(query_token) {
        Some(t) => t,
        None => {
            return (
                StatusCode::UNAUTHORIZED,
                Json(json!({ "error": "未授权：请登录或提供有效 Token" })),
            )
                .into_response();
        }
    };

    let method = req.method().clone();
    // 两类机器 Token 语义必须区分（评审 D-03）：
    // - COCKTAIL_API_TOKEN：owner 级，保持原有超管语义；
    // - COCKTAIL_PLUGIN_TOKEN / data/.plugin-token：只为受限的 `plugin` 角色，
    //   并且额外受 plugin_path_allowed 的路径白名单约束。
    let api_machine = state
        .env_api_token
        .as_ref()
        .is_some_and(|t| crate::crypto::ct_eq(t.as_bytes(), token.as_bytes()));
    let plugin_machine = !state.plugin_token.is_empty()
        && crate::crypto::ct_eq(state.plugin_token.as_bytes(), token.as_bytes());
    let is_machine = api_machine || plugin_machine;
    let (role, csrf, actor) = if api_machine {
        (owner.role, String::new(), "machine".to_string())
    } else if plugin_machine {
        ("plugin".to_string(), String::new(), "plugin".to_string())
    } else {
        let session = match crate::db::session_lookup(&conn, &token) {
            Ok(session) => session,
            Err(e) => return auth_database_unavailable(e),
        };
        match session {
            Some(s) => (s.admin.role, s.csrf_token, s.admin.username),
            None => {
                return (
                    StatusCode::UNAUTHORIZED,
                    Json(json!({ "error": "登录已过期，请重新登录" })),
                )
                    .into_response();
            }
        }
    };

    drop(conn);
    // 插件 Token 路径白名单（评审 D-03）：即使权限词表被放宽，
    // 也不能触达 /system、/users、/settings、/extensions、/audit、
    // /auth/2fa、/setup 等管理面。
    if plugin_machine && !plugin_path_allowed(&method, &path) {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({
                "error": "插件 Token 无权访问该路径",
                "code": "plugin_path_forbidden",
            })),
        )
            .into_response();
    }

    if is_mutation(&method) && !is_machine {
        let provided = req
            .headers()
            .get("x-cocktail-csrf")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        if csrf.is_empty() || provided != csrf {
            return (
                StatusCode::FORBIDDEN,
                Json(json!({ "error": "CSRF 校验失败，请刷新页面后重试" })),
            )
                .into_response();
        }
    }

    let perm = required_perm(&method, &path);
    if !crate::auth::can(&role, perm) {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({
                "error": format!("权限不足：需要 {perm} 权限（当前角色 {role}）"),
                "code": "forbidden",
                "required": perm,
            })),
        )
            .into_response();
    }

    // Cookie / query-token 会话已在中间件完成认证；向后续 handler 注入
    // 等价的 Authorization 头，保证仍按 Bearer 取 token 的 handler
    // （current_admin / bearer_from_headers）对 Cookie 会话同样可用。
    if !req
        .headers()
        .contains_key(axum::http::header::AUTHORIZATION)
    {
        if let Ok(value) = axum::http::HeaderValue::from_str(&format!("Bearer {token}")) {
            req.headers_mut()
                .insert(axum::http::header::AUTHORIZATION, value);
        }
    }

    crate::util::with_plugin_machine(
        plugin_machine,
        crate::util::with_actor(actor, next.run(req)),
    )
    .await
}

/// 插件 Token 允许的路径集合。保持与 `plugin_bridge::deny_control` 一致：
/// - `/api/v1/instances` 前缀：读实例/文件/日志、启动停止、控制台、玩家等；
/// - `/api/v1/nodes`：只读（插件 SDK `ListNodesAsync` 依赖）；
/// - `/api/v1/events`：只读；
/// - `/api/v1/tutorials`、`/api/v1/health`。
/// 其余一律 403，写权限仍由 plugin 角色的权限词表二次约束。
fn plugin_path_allowed(method: &axum::http::Method, path: &str) -> bool {
    let read = matches!(*method, axum::http::Method::GET | axum::http::Method::HEAD);
    if path == "/api/v1/health" {
        return true;
    }
    if path == "/api/v1/instances" || path.starts_with("/api/v1/instances/") {
        return true;
    }
    if path == "/api/v1/nodes" || path.starts_with("/api/v1/nodes/") {
        return read;
    }
    if path == "/api/v1/events" || path.starts_with("/api/v1/events/") {
        return read;
    }
    if path == "/api/v1/tutorials" || path.starts_with("/api/v1/tutorials/") {
        return true;
    }
    false
}

async fn apply_security_headers(
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    let api = req.uri().path().starts_with("/api/");
    let mut res = next.run(req).await;
    let headers = res.headers_mut();
    if api {
        headers.insert(
            axum::http::header::CACHE_CONTROL,
            axum::http::HeaderValue::from_static("no-store"),
        );
    }
    for (name, value) in crate::hardening::security_headers() {
        if let (Ok(n), Ok(v)) = (
            axum::http::HeaderName::from_bytes(name.as_bytes()),
            axum::http::HeaderValue::from_str(&value),
        ) {
            headers.insert(n, v);
        }
    }
    res
}

fn cors_origins() -> tower_http::cors::AllowOrigin {
    let mut origins: Vec<axum::http::HeaderValue> = Vec::new();
    if let Ok(raw) = std::env::var("COCKTAIL_CORS_ORIGINS") {
        for part in raw.split(',') {
            let trimmed = part.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Ok(v) = axum::http::HeaderValue::from_str(trimmed) {
                origins.push(v);
            }
        }
    }
    for fallback in [
        "http://127.0.0.1:5173",
        "http://localhost:5173",
        "http://127.0.0.1:11011",
        "http://localhost:11011",
    ] {
        if let Ok(v) = axum::http::HeaderValue::from_str(fallback) {
            origins.push(v);
        }
    }
    tower_http::cors::AllowOrigin::list(origins)
}

fn query_token_allowed(method: &axum::http::Method, path: &str) -> bool {
    matches!(*method, axum::http::Method::GET | axum::http::Method::HEAD)
        && (path.ends_with("/files/download")
            || path.ends_with("/worlds/download")
            || path.ends_with("/backups/download")
            || path.ends_with("/logs/ws")
            || path.ends_with("/events/ws"))
}

fn cookie_value(raw: &str) -> Option<String> {
    for pair in raw.split(';') {
        let pair = pair.trim();
        if let Some(v) = pair.strip_prefix("cocktail_token=") {
            if !v.is_empty() {
                return Some(v.to_string());
            }
        }
    }
    None
}

fn percent_decode(s: &str) -> String {
    let mut out = String::new();
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(v) =
                u8::from_str_radix(std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or(""), 16)
            {
                out.push(v as char);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i] as char);
        i += 1;
    }
    out
}

#[cfg(test)]
mod progress_event_tests {
    #[test]
    fn milestones_are_per_transfer_and_ignore_unknown_totals() {
        let mut m = super::TransferMilestones::default();
        assert!(!m.advance("a", None));
        assert!(!m.advance("a", Some(24.9)));
        assert!(m.advance("a", Some(25.0)));
        assert!(!m.advance("a", Some(49.0)));
        assert!(m.advance("b", Some(30.0)));
        assert!(m.advance("a", Some(51.0)));
        assert!(m.advance("a", Some(75.0)));
        assert!(!m.advance("a", Some(100.0)));
    }

    use super::map_init_event;
    use cocktail_shared::{model::InstanceEvent, proto::Event};
    use serde_json::json;

    #[test]
    fn progress_preserves_identity_unknown_length_and_extract_stage() {
        for method in ["download.progress", "extract.progress"] {
            let event = Event::new(
                method,
                json!({"id":"job-a", "label":"server.zip", "received":512,
                "total":null, "stage":"merge"}),
            );
            let Some(InstanceEvent::DownloadProgress {
                id,
                phase,
                pct,
                label,
                received,
                ..
            }) = map_init_event(&event)
            else {
                panic!("missing progress")
            };
            assert_eq!(id, "job-a");
            assert_eq!(received, 512);
            assert_eq!(pct, None);
            if method.starts_with("extract") {
                assert_eq!(phase, "extract");
                assert!(label.contains("写入实例目录"));
            }
        }
    }

    #[test]
    fn empty_completion_is_complete_and_failures_keep_progress() {
        let done = Event::new(
            "download.completed",
            json!({"id":"empty", "label":"empty", "received":0, "total":0}),
        );
        assert!(matches!(
            map_init_event(&done),
            Some(InstanceEvent::DownloadProgress {
                pct: Some(100.0),
                ..
            })
        ));
        let failed = Event::new(
            "extract.failed",
            json!({"id":"bad", "label":"bad.zip", "received":128, "total":null, "error":"invalid archive"}),
        );
        assert!(
            matches!(map_init_event(&failed), Some(InstanceEvent::DownloadProgress { phase, received:128, pct:None, .. }) if phase == "failed")
        );
        assert!(map_init_event(&Event::new("extract.progress", json!({}))).is_none());
    }
}

#[cfg(test)]
mod security_tests {
    use super::*;

    #[test]
    fn control_bind_defaults_to_loopback_and_rejects_invalid_addresses() {
        for value in [None, Some(" ")] {
            assert_eq!(
                state::control_bind(value).unwrap().to_string(),
                "127.0.0.1:11011"
            );
        }
        assert!(state::control_bind(Some("invalid")).is_err());
        for addr in ["0.0.0.0:9000", "[::1]:9001"] {
            assert_eq!(state::control_bind(Some(addr)).unwrap().to_string(), addr);
        }
    }

    #[tokio::test]
    async fn api_cache_policy_includes_errors_and_preserves_static_assets() {
        let app = Router::new()
            .fallback(|| async { ([("cache-control", "public")], "response") })
            .route(
                "/api/v1/auth/me",
                axum::routing::get(|| async { StatusCode::UNAUTHORIZED }),
            )
            .layer(middleware::from_fn(apply_security_headers));
        for (uri, policy) in [
            ("/api/v1/auth/me", "no-store"),
            ("/api/v1/settings", "no-store"),
            ("/assets/app.js", "public"),
        ] {
            let res = app
                .clone()
                .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(res.headers()["cache-control"], policy);
        }
    }

    #[test]
    fn properties_read_requires_file_permission() {
        let perm = required_perm(
            &axum::http::Method::GET,
            "/api/v1/instances/test/properties",
        );
        assert_eq!(perm, "files.read");
        assert!(!crate::auth::can("observer", perm));
        assert!(!crate::auth::can("support", perm));
        assert!(crate::auth::can("developer", perm));
    }
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use http_body_util::BodyExt;
    use tower::ServiceExt;

    const PLUGIN_TOKEN: &str = "pt_test_token";

    async fn state_with_plugin_token(tmp: &tempfile::TempDir) -> SharedState {
        let state =
            crate::state::test_state_with_tokens(&tmp.path().join("t.db"), None, PLUGIN_TOKEN)
                .await;
        let (status, _) = crate::api::handlers::testutil::request(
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
        assert_eq!(status, StatusCode::OK, "setup should succeed");
        state
    }

    async fn call_json(
        state: &SharedState,
        method: &str,
        uri: &str,
        bearer: Option<&str>,
        body: Option<serde_json::Value>,
    ) -> (StatusCode, serde_json::Value) {
        let mut builder = Request::builder().method(method).uri(uri);
        if let Some(token) = bearer {
            builder = builder.header("Authorization", format!("Bearer {token}"));
        }
        let req = match body {
            Some(v) => builder
                .header("content-type", "application/json")
                .body(Body::from(serde_json::to_vec(&v).unwrap()))
                .unwrap(),
            None => builder.body(Body::empty()).unwrap(),
        };
        let res = api_router(state.clone()).oneshot(req).await.unwrap();
        let status = res.status();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        let json = serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null);
        (status, json)
    }

    async fn call(
        state: &SharedState,
        method: &str,
        uri: &str,
        bearer: Option<&str>,
    ) -> (StatusCode, serde_json::Value) {
        call_json(state, method, uri, bearer, None).await
    }

    async fn call_session(
        state: &SharedState,
        method: &str,
        uri: &str,
        token: &str,
        csrf: &str,
        body: Option<serde_json::Value>,
    ) -> (StatusCode, serde_json::Value) {
        let builder = Request::builder()
            .method(method)
            .uri(uri)
            .header("Authorization", format!("Bearer {token}"))
            .header("X-Cocktail-CSRF", csrf);
        let req = match body {
            Some(v) => builder
                .header("content-type", "application/json")
                .body(Body::from(serde_json::to_vec(&v).unwrap()))
                .unwrap(),
            None => builder.body(Body::empty()).unwrap(),
        };
        let res = api_router(state.clone()).oneshot(req).await.unwrap();
        let status = res.status();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        let json = serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null);
        (status, json)
    }

    #[tokio::test]
    async fn observer_cookie_can_end_own_session_only_with_csrf() {
        let tmp = tempfile::tempdir().unwrap();
        let state = state_with_plugin_token(&tmp).await;
        let (token, csrf) = {
            let conn = state.db.get().unwrap();
            let owner = db::superadmin(&conn).unwrap().unwrap();
            db::insert_admin(
                &conn,
                "reader",
                &owner.password_hash,
                "observer",
                &owner.created_at,
            )
            .unwrap();
            let reader = db::admin_by_username(&conn, "reader").unwrap().unwrap();
            auth::create_session(&conn, &reader).unwrap()
        };
        let app = api_router(state);
        for (method, uri, proof, status) in [
            ("GET", "/api/v1/auth/me", "", StatusCode::OK),
            ("POST", "/api/v1/auth/logout", "", StatusCode::FORBIDDEN),
            (
                "PUT",
                "/api/v1/settings",
                csrf.as_str(),
                StatusCode::FORBIDDEN,
            ),
            (
                "POST",
                "/api/v1/auth/logout",
                csrf.as_str(),
                StatusCode::NO_CONTENT,
            ),
            ("GET", "/api/v1/auth/me", "", StatusCode::UNAUTHORIZED),
        ] {
            let req = Request::builder()
                .method(method)
                .uri(uri)
                .header("cookie", format!("cocktail_token={token}"))
                .header("x-cocktail-csrf", proof)
                .body(Body::empty())
                .unwrap();
            let res = app.clone().oneshot(req).await.unwrap();
            assert_eq!(res.status(), status, "{method} {uri}");
        }
        assert_eq!(
            required_perm(&axum::http::Method::PUT, "/api/v1/auth/password"),
            "view"
        );
    }

    #[tokio::test]
    async fn database_read_errors_preserve_session_and_setup_status() {
        let tmp = tempfile::tempdir().unwrap();
        let state = state_with_plugin_token(&tmp).await;
        let (token, _) = login_session(&state, "rootadmin", "S3cretPass!123").await;
        let conn = state.db.get().unwrap();
        conn.execute("ALTER TABLE sessions RENAME TO unavailable_sessions", [])
            .unwrap();
        let (status, body) = call(&state, "GET", "/api/v1/auth/me", Some(&token)).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(body["code"], "db_unavailable");
        conn.execute("ALTER TABLE unavailable_sessions RENAME TO sessions", [])
            .unwrap();
        assert_eq!(
            call(&state, "GET", "/api/v1/auth/me", Some(&token)).await.0,
            StatusCode::OK
        );
        conn.execute("ALTER TABLE admins RENAME TO unavailable_admins", [])
            .unwrap();
        let (status, body) = call(&state, "GET", "/api/v1/auth/me", Some(&token)).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(body["code"], "db_unavailable");
        let (status, _) = crate::api::handlers::testutil::request(
            &state,
            "POST",
            "/api/v1/auth/login",
            None,
            Some(json!({"username":"rootadmin","password":"S3cretPass!123"})),
        )
        .await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    }

    async fn login_session(
        state: &SharedState,
        username: &str,
        password: &str,
    ) -> (String, String) {
        let (status, v) = crate::api::handlers::testutil::request(
            state,
            "POST",
            "/api/v1/auth/login",
            None,
            Some(serde_json::json!({ "username": username, "password": password })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "login for {username} failed: {v}");
        (
            v["token"].as_str().expect("token").to_string(),
            v["csrf_token"].as_str().expect("csrf").to_string(),
        )
    }

    /// 批量操作的动作在请求体里：support / developer 只有 stop，没有 settings，
    /// 不能借 /fleet/bulk 的 delete 分支绕过单实例删除权限。
    #[tokio::test]
    async fn bulk_delete_requires_settings_even_with_stop_permission() {
        let tmp = tempfile::tempdir().unwrap();
        let state = state_with_plugin_token(&tmp).await;
        let owner = login_session(&state, "rootadmin", "S3cretPass!123").await;
        for (username, role) in [("support1", "support"), ("admin1", "admin")] {
            let (status, body) = crate::api::handlers::testutil::request(
                &state,
                "POST",
                "/api/v1/users",
                Some(&owner.0),
                Some(serde_json::json!({
                    "username": username,
                    "password": "S3cretPass!123",
                    "role": role,
                })),
            )
            .await;
            assert_eq!(status, StatusCode::CREATED, "create {role} failed: {body}");
        }

        let (support_token, support_csrf) =
            login_session(&state, "support1", "S3cretPass!123").await;
        let (status, body) = call_session(
            &state,
            "POST",
            "/api/v1/fleet/bulk",
            &support_token,
            &support_csrf,
            Some(serde_json::json!({ "action": "delete", "ids": ["nope"] })),
        )
        .await;
        assert_eq!(
            status,
            StatusCode::FORBIDDEN,
            "support must not bulk-delete: {body}"
        );

        // admin 拥有 settings，可以通过权限检查；不存在的 id 由业务层返回 failed。
        let (admin_token, admin_csrf) = login_session(&state, "admin1", "S3cretPass!123").await;
        let (status, body) = call_session(
            &state,
            "POST",
            "/api/v1/fleet/bulk",
            &admin_token,
            &admin_csrf,
            Some(serde_json::json!({ "action": "delete", "ids": ["nope"] })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "admin bulk delete: {body}");
        assert_eq!(body["failed"][0]["id"], "nope");
    }

    /// 插件 Token 不得访问管理面，但保留实例只读/节点只读等 SDK 能力。
    #[tokio::test]
    async fn plugin_token_is_scoped_by_path_whitelist() {
        let tmp = tempfile::tempdir().unwrap();
        let state = state_with_plugin_token(&tmp).await;

        for uri in [
            "/api/v1/system/units",
            "/api/v1/system/jobs",
            "/api/v1/settings",
            "/api/v1/users",
            "/api/v1/audit",
            "/api/v1/auth/2fa/status",
            "/api/v1/extensions",
        ] {
            let (status, body) = call(&state, "GET", uri, Some(PLUGIN_TOKEN)).await;
            assert_eq!(
                status,
                StatusCode::FORBIDDEN,
                "{uri} must be denied: {body}"
            );
        }

        let (status, _) = call(&state, "GET", "/api/v1/instances", Some(PLUGIN_TOKEN)).await;
        assert_eq!(status, StatusCode::OK);
        let (status, _) = call(&state, "GET", "/api/v1/nodes", Some(PLUGIN_TOKEN)).await;
        assert_eq!(status, StatusCode::OK);
    }

    /// 插件 Token 即使路径被白名单放行，也受 plugin 角色权限词表约束。
    #[tokio::test]
    async fn plugin_token_has_no_admin_permissions() {
        let tmp = tempfile::tempdir().unwrap();
        let state = state_with_plugin_token(&tmp).await;
        // 创建实例走 instances.manage：插件可以到达 handler（空 body 由 handler 拒绝，
        // 但绝不能再是 403 权限拒绝），内置 GameOps 插件据此创建托管实例。
        let (status, _) = call_json(
            &state,
            "POST",
            "/api/v1/instances",
            Some(PLUGIN_TOKEN),
            Some(serde_json::json!({})),
        )
        .await;
        assert_ne!(
            status,
            StatusCode::FORBIDDEN,
            "instances.manage must let plugin reach create-instance handler"
        );
        assert!(
            status.is_client_error(),
            "empty create body should be rejected by handler, got {status}"
        );
        // 更新实例 / apply spec 同样只要求 instances.manage，不再 403。
        for (method, uri) in [
            ("PUT", "/api/v1/instances/nope"),
            ("PUT", "/api/v1/instances/nope/spec"),
        ] {
            let (status, _) = call_json(
                &state,
                method,
                uri,
                Some(PLUGIN_TOKEN),
                Some(serde_json::json!({ "name": "x" })),
            )
            .await;
            assert_ne!(
                status,
                StatusCode::FORBIDDEN,
                "{method} {uri} must not be 403"
            );
        }
        // 删除实例需要 settings 权限，plugin 角色没有。
        let (status, _) = call(
            &state,
            "DELETE",
            "/api/v1/instances/nope",
            Some(PLUGIN_TOKEN),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        // 创建备份需要 backups 写权限，plugin 角色只有 backups.read。
        let (status, _) = call(
            &state,
            "POST",
            "/api/v1/instances/nope/backups",
            Some(PLUGIN_TOKEN),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN);
    }
}
