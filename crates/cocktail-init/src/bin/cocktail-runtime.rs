//! cocktail-runtime：detached Unit/runtime manager。
//!
//! 用法：`cocktail-runtime --serve <socket>`。
//! 日志写 stderr（control 以 detached 方式拉起时重定向到 data/logs/runtime.log）。

use std::path::PathBuf;

fn main() -> std::io::Result<()> {
    cocktail_shared::signing::enforce(env!("CARGO_BIN_NAME"));
    let _ = tracing_subscriber::fmt()
        .with_writer(cocktail_shared::logging::LogWriter::default)
        .event_format(cocktail_shared::logging::CocktailFormat)
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .try_init();

    let mut args = std::env::args().skip(1);
    let mut socket: Option<PathBuf> = None;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--serve" => socket = args.next().map(PathBuf::from),
            "--version" => {
                println!("{}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            other => {
                eprintln!("unknown argument: {other}");
                std::process::exit(2);
            }
        }
    }
    let socket = socket.unwrap_or_else(|| {
        eprintln!("usage: cocktail-runtime --serve <socket>");
        std::process::exit(2);
    });

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    runtime.block_on(cocktail_init::serve::run(&socket))
}
