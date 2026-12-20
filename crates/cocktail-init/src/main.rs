//! cocktail-init 入口：从 stdin 读 JSON-RPC 帧，dispatch，写 Response 到 stdout。
//!
//! 日志走 stderr（control 端转发到自己的 tracing）。
//! control 退出时关闭 stdin，本进程读到 EOF 自然退出。
//!
//! 全部 method 注册在 [`cocktail_init::rpc::build_server`]，子进程模式与
//! control 侧进程内 fallback 共用同一份实现。

use cocktail_init::build_server;

#[tokio::main(flavor = "current_thread")]
async fn main() -> std::io::Result<()> {
    cocktail_shared::signing::enforce(env!("CARGO_BIN_NAME"));
    let mut args = std::env::args().skip(1);
    match args.next().as_deref() {
        Some("--stdin-bridge") => {
            return cocktail_init::stdin_bridge::run_stdin_bridge(&args.next().unwrap_or_default())
                .map_err(|e| std::io::Error::other(e.to_string()));
        }
        Some("--serve") => {
            // 兼容旧二进制名：cocktail-init --serve <socket> 等同 cocktail-runtime。
            let socket = args.next().unwrap_or_default();
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()?;
            return runtime.block_on(cocktail_init::serve::run(std::path::Path::new(&socket)));
        }
        _ => {}
    }
    // 日志走 stderr（control 端转发到自己的 tracing）。
    let _ = tracing_subscriber::fmt()
        .with_writer(cocktail_shared::logging::LogWriter::default)
        .event_format(cocktail_shared::logging::CocktailFormat)
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .try_init();

    tracing::info!("cocktail-init starting (pid={})", std::process::id());

    // 用 stdin/stdout 跑主循环
    let stdin = tokio::io::stdin();
    let stdout = tokio::io::stdout();
    build_server().run(stdin, stdout).await
}
