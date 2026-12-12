//! Detached runtime manager：Unix socket 上的 JSON-RPC 服务端。
//!
//! 与 embedded 子进程共用 [`crate::build_server`] 的 handler；每个连接一个
//! `Server::run`。manager 不随 control 断开而退出，只有 `runtime.shutdown`
//! 或进程信号才会结束。子进程（Java/容器）不因 manager 退出而被杀，下一次
//! manager 通过 pid/start-time/workdir 重新 adopt。

use std::path::Path;
use std::sync::OnceLock;

#[cfg(all(test, unix))]
use std::time::Duration;

use tokio::sync::Notify;

static SHUTDOWN: OnceLock<Notify> = OnceLock::new();

fn shutdown_notify() -> &'static Notify {
    SHUTDOWN.get_or_init(Notify::new)
}

/// 请求 manager 停止接受新连接并退出（不清理子进程）。
pub fn request_shutdown() {
    shutdown_notify().notify_waiters();
}

#[cfg(unix)]
pub async fn run(socket: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;

    if let Some(parent) = socket.parent() {
        std::fs::create_dir_all(parent)?;
        let _ = std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700));
    }
    if socket.exists() {
        // 能连上说明已有 manager；连不上视为上次崩溃留下的 stale socket。
        match tokio::net::UnixStream::connect(socket).await {
            Ok(_) => {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::AddrInUse,
                    format!("runtime manager already listening on {}", socket.display()),
                ));
            }
            Err(_) => {
                let _ = std::fs::remove_file(socket);
            }
        }
    }

    let listener = tokio::net::UnixListener::bind(socket)?;
    std::fs::set_permissions(socket, std::fs::Permissions::from_mode(0o600))?;
    tracing::info!(
        socket = %socket.display(),
        pid = std::process::id(),
        "cocktail runtime manager listening"
    );

    let notify = shutdown_notify();
    loop {
        tokio::select! {
            _ = notify.notified() => {
                tracing::info!("runtime manager shutdown requested");
                break;
            }
            accepted = listener.accept() => {
                let (stream, _) = accepted?;
                tokio::spawn(async move {
                    let (reader, writer) = stream.into_split();
                    if let Err(e) = crate::build_server().run(reader, writer).await {
                        tracing::warn!(error = %e, "runtime connection ended with error");
                    }
                });
            }
        }
    }

    let _ = std::fs::remove_file(socket);
    Ok(())
}

#[cfg(windows)]
pub async fn run(socket: &Path) -> std::io::Result<()> {
    let _ = socket;
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "detached runtime is not enabled on Windows yet; set COCKTAIL_RUNTIME_EMBEDDED=1",
    ))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    async fn rpc_info(socket: &Path) -> std::io::Result<serde_json::Value> {
        let mut stream = tokio::net::UnixStream::connect(socket).await?;
        let body = serde_json::to_vec(&serde_json::json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "runtime.info",
            "params": null,
        }))?;
        stream.write_all(&(body.len() as u32).to_be_bytes()).await?;
        stream.write_all(&body).await?;
        let mut len = [0u8; 4];
        stream.read_exact(&mut len).await?;
        let mut buf = vec![0u8; u32::from_be_bytes(len) as usize];
        stream.read_exact(&mut buf).await?;
        Ok(serde_json::from_slice(&buf)?)
    }

    #[tokio::test]
    async fn serves_multiple_connections_and_shuts_down() {
        let tmp = tempfile::tempdir().unwrap();
        let socket = tmp.path().join("runtime.sock");
        let task = tokio::spawn({
            let socket = socket.clone();
            async move { run(&socket).await }
        });

        for _ in 0..100 {
            if socket.exists() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let first = rpc_info(&socket).await.expect("first connection");
        assert_eq!(first["result"]["version"], env!("CARGO_PKG_VERSION"));
        // 第一个连接关闭后 manager 仍在监听。
        let second = rpc_info(&socket).await.expect("second connection");
        assert!(second["result"]["pid"].as_u64().unwrap_or_default() > 0);

        request_shutdown();
        let joined = tokio::time::timeout(Duration::from_secs(2), task)
            .await
            .expect("serve exits")
            .expect("join");
        assert!(joined.is_ok());
        assert!(!socket.exists(), "socket cleaned up");
    }
}
