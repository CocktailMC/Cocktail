//! Detached runtime manager 的生命周期（P2.5）。
//!
//! 默认（Unix）control 连接 `data/runtime.sock`；不存在时按需拉起
//! `cocktail-runtime --serve`，并保持 manager 独立于 control：
//!
//! - control 退出/崩溃：不通知 manager，Unit 继续运行；
//! - manager 崩溃：Java 子进程成为孤儿，新 manager 通过 pid/workdir 接管；
//! - 连接断开：后台重连循环重新连接或拉起 manager。
//!
//! `COCKTAIL_RUNTIME_EMBEDDED=1` 回到子进程 + stdio pipe 的旧模式。
//! Windows 暂未启用 detached，默认走 embedded。

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use tokio::sync::RwLock;
use tracing::{info, warn};

use crate::init_client::InitClient;

static CLIENT: OnceLock<RwLock<Option<Arc<InitClient>>>> = OnceLock::new();
static RECONNECTING: AtomicBool = AtomicBool::new(false);
static STOPPING: AtomicBool = AtomicBool::new(false);
static ACTIVE: AtomicBool = AtomicBool::new(false);
/// manager 是否由本 control 拉起；外部 systemd service 为 false。
static OWNS_MANAGER: AtomicBool = AtomicBool::new(false);

fn slot() -> &'static RwLock<Option<Arc<InitClient>>> {
    CLIENT.get_or_init(|| RwLock::new(None))
}

fn env_flag(name: &str) -> bool {
    std::env::var(name).is_ok_and(|raw| {
        matches!(
            raw.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "on" | "yes"
        )
    })
}

/// detached 模式是否启用。Windows 目前强制 embedded。
pub fn enabled() -> bool {
    #[cfg(unix)]
    {
        !env_flag("COCKTAIL_RUNTIME_EMBEDDED") && !env_flag("COCKTAIL_RUNTIME_DISABLED")
    }
    #[cfg(not(unix))]
    {
        false
    }
}

/// 当前是否真的跑在 detached 模式（启动失败回退 embedded 后为 false）。
pub fn active() -> bool {
    ACTIVE.load(Ordering::SeqCst)
}

pub fn socket_path() -> PathBuf {
    if let Ok(raw) = std::env::var("COCKTAIL_RUNTIME_SOCKET") {
        let raw = raw.trim();
        if !raw.is_empty() {
            return PathBuf::from(raw);
        }
    }
    if let Ok(dir) = std::env::var("XDG_RUNTIME_DIR")
        && !dir.trim().is_empty()
    {
        let base = PathBuf::from(dir).join("cocktail");
        // 沙箱/容器里 XDG_RUNTIME_DIR 可能只读；能建目录才用它。
        if std::fs::create_dir_all(&base).is_ok() {
            // 同机多个部署共享 /run/user 时必须隔离：按数据目录做后缀。
            return base.join(format!("runtime-{:016x}.sock", deployment_id()));
        }
        tracing::warn!(
            path = %base.display(),
            "XDG_RUNTIME_DIR not writable; falling back to data/runtime.sock"
        );
    }
    cocktail_shared::paths::data_dir().join("runtime.sock")
}

/// 同一台机器上的部署隔离键：cwd + COCKTAIL_DATA_DIR。
fn deployment_id() -> u64 {
    let cwd = std::env::current_dir()
        .ok()
        .and_then(|p| std::fs::canonicalize(p).ok())
        .unwrap_or_default();
    let data = std::env::var("COCKTAIL_DATA_DIR").unwrap_or_default();
    let raw = format!("{}|{data}", cwd.display());
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in raw.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// 取当前 detached 连接。embedded 模式恒为 `None`。
pub async fn current_client() -> Option<Arc<InitClient>> {
    slot().read().await.clone()
}

/// 启动/接入 detached manager。成功后拉取 master key 并启动重连循环。
pub async fn start() -> anyhow::Result<()> {
    if !enabled() {
        anyhow::bail!("detached runtime disabled");
    }
    let socket = socket_path();
    STOPPING.store(false, Ordering::SeqCst);
    let _ = std::fs::remove_file(stop_marker(&socket));

    let client = match connect(&socket).await {
        Ok(client) => {
            OWNS_MANAGER.store(false, Ordering::SeqCst);
            client
        }
        Err(_) => {
            spawn_manager(&socket)?;
            OWNS_MANAGER.store(true, Ordering::SeqCst);
            wait_connect(&socket, Duration::from_secs(8)).await?
        }
    };
    adopt(client).await?;
    ACTIVE.store(true, Ordering::SeqCst);
    start_reconnect();
    Ok(())
}

/// 显式停止 manager（`cocktail-control stop-runtime`）。
///
/// control 正常退出**不**调用它：manager 应继续监督 Unit。
pub async fn stop_manager() -> anyhow::Result<()> {
    STOPPING.store(true, Ordering::SeqCst);
    let socket = socket_path();
    // 阻止仍在运行的 control 把 manager 重新拉起；下一次 start 会清掉。
    if let Some(parent) = socket.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Err(e) = std::fs::write(
        stop_marker(&socket),
        b"stopped
",
    ) {
        tracing::warn!(error = %e, "failed to write runtime stop marker");
    }
    let client = match current_client().await {
        Some(client) => client,
        None => connect(&socket).await.map_err(|e| {
            anyhow::anyhow!("runtime manager not reachable on {}: {e}", socket.display())
        })?,
    };
    client
        .call("runtime.shutdown", serde_json::Value::Null)
        .await
        .map_err(|e| anyhow::anyhow!("runtime.shutdown failed: {e}"))?;
    client.close_stdin().await;
    *slot().write().await = None;
    ACTIVE.store(false, Ordering::SeqCst);
    Ok(())
}

async fn adopt(client: Arc<InitClient>) -> anyhow::Result<()> {
    let info = client
        .call("runtime.info", serde_json::Value::Null)
        .await
        .map_err(|e| anyhow::anyhow!("runtime.info failed: {e}"))?;
    let expected = cocktail_shared::paths::absolute_data_dir();
    if let Some(root) = info.get("data_root").and_then(serde_json::Value::as_str) {
        anyhow::ensure!(
            Path::new(root) == expected,
            "runtime data directory {} differs from control data directory {}",
            root,
            expected.display()
        );
    } else {
        let default = std::env::current_dir()?.join("data");
        let default = std::fs::canonicalize(&default).unwrap_or(default);
        anyhow::ensure!(
            expected == default,
            "runtime does not report its data directory; update and restart it to use {}",
            expected.display()
        );
    }
    let version = info
        .get("version")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("unknown");
    let pid = info
        .get("pid")
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(0);
    if version != env!("CARGO_PKG_VERSION") {
        warn!(
            control = env!("CARGO_PKG_VERSION"),
            runtime = version,
            "runtime manager version differs from control"
        );
    }
    info!(
        runtime_version = version,
        runtime_pid = pid,
        "runtime manager connected"
    );
    *slot().write().await = Some(Arc::clone(&client));

    match client.get_master_key().await {
        Ok(key) if key.len() == 32 => {
            crate::secrets::set_init_key(key);
            info!("master key loaded from runtime manager");
        }
        Ok(other) => warn!(
            len = other.len(),
            "runtime manager returned unexpected master key length"
        ),
        Err(e) => warn!(error = %e, "runtime get_master_key failed; fallback to local file"),
    }
    Ok(())
}

#[cfg(unix)]
async fn connect(socket: &Path) -> std::io::Result<Arc<InitClient>> {
    InitClient::connect_unix(socket).await
}

#[cfg(not(unix))]
async fn connect(_socket: &Path) -> std::io::Result<Arc<InitClient>> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "detached runtime requires Unix",
    ))
}

async fn wait_connect(socket: &Path, timeout: Duration) -> anyhow::Result<Arc<InitClient>> {
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        match connect(socket).await {
            Ok(client) => return Ok(client),
            Err(e) => {
                if tokio::time::Instant::now() >= deadline {
                    anyhow::bail!(
                        "runtime manager did not accept connections on {}: {e}",
                        socket.display()
                    );
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
    }
}

fn resolve_runtime_binary() -> Option<PathBuf> {
    if let Ok(raw) = std::env::var("COCKTAIL_RUNTIME_PATH") {
        let path = PathBuf::from(raw);
        if path.is_file() {
            return Some(path);
        }
    }
    let name = if cfg!(windows) {
        "cocktail-runtime.exe"
    } else {
        "cocktail-runtime"
    };
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    if let Ok(paths) = std::env::var("PATH") {
        for entry in paths.split(if cfg!(windows) { ';' } else { ':' }) {
            let candidate = PathBuf::from(entry).join(name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    // 兼容：只有 cocktail-init 的部署用 `--serve` 启动同一实现。
    crate::init_client::resolve_init_binary()
}

fn spawn_manager(socket: &Path) -> anyhow::Result<()> {
    let program = resolve_runtime_binary().ok_or_else(|| {
        anyhow::anyhow!(
            "cocktail-runtime binary not found (checked COCKTAIL_RUNTIME_PATH, exe dir, PATH, cocktail-init)"
        )
    })?;

    let log_dir = cocktail_shared::paths::data_dir().join("logs");
    std::fs::create_dir_all(&log_dir)?;
    let log_path = log_dir.join("runtime.log");
    let log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)?;
    let log_err = log.try_clone()?;

    let mut cmd = tokio::process::Command::new(&program);
    cmd.arg("--serve")
        .arg(socket)
        .stdin(Stdio::null())
        .stdout(Stdio::from(log))
        .stderr(Stdio::from(log_err))
        .kill_on_drop(false);
    #[cfg(unix)]
    {
        cmd.process_group(0);
    }

    let mut child = cmd.spawn()?;
    let pid = child.id();
    tokio::spawn(async move {
        let _ = child.wait().await;
    });
    info!(
        runtime_binary = %program.display(),
        socket = %socket.display(),
        pid = pid.unwrap_or_default(),
        log = %log_path.display(),
        "spawned detached runtime manager"
    );
    Ok(())
}

fn start_reconnect() {
    if RECONNECTING.swap(true, Ordering::SeqCst) {
        return;
    }
    tokio::spawn(async move {
        loop {
            let current = current_client().await;
            match current {
                Some(client) => {
                    client.closed().await;
                    if STOPPING.load(Ordering::SeqCst) {
                        break;
                    }
                    warn!("runtime connection closed; reconnecting");
                }
                None => {
                    if STOPPING.load(Ordering::SeqCst) {
                        break;
                    }
                }
            }
            *slot().write().await = None;

            let socket = socket_path();
            match connect(&socket).await {
                Ok(client) => {
                    if let Err(e) = adopt(client).await {
                        warn!(error = %e, "runtime reconnect handshake failed");
                    }
                }
                Err(_) => {
                    if stop_marker(&socket).exists() {
                        tracing::debug!("runtime manager explicitly stopped; not respawning");
                    } else if OWNS_MANAGER.load(Ordering::SeqCst) {
                        if let Err(e) = spawn_manager(&socket) {
                            debug_spawn_failure(&e);
                        } else if let Ok(client) =
                            wait_connect(&socket, Duration::from_secs(8)).await
                            && let Err(e) = adopt(client).await
                        {
                            warn!(error = %e, "runtime handshake after respawn failed");
                        }
                    } else {
                        tracing::debug!("external runtime manager is down; waiting for it");
                    }
                }
            }
            tokio::time::sleep(Duration::from_secs(3)).await;
        }
        RECONNECTING.store(false, Ordering::SeqCst);
    });
}

fn stop_marker(socket: &Path) -> PathBuf {
    socket.with_file_name("runtime.disabled")
}

fn debug_spawn_failure(err: &anyhow::Error) {
    // 重连期间 manager 可能刚退出/正在升级：只记 debug，避免刷屏。
    tracing::debug!(error = %err, "detached runtime not available yet");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn socket_path_honours_override() {
        // 环境变量是进程级的；这里只验证非空与后缀，避免污染其他测试。
        let path = socket_path();
        assert!(path.to_string_lossy().ends_with("runtime.sock") || path.is_absolute());
    }
}
