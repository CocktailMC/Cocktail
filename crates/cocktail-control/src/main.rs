fn main() {
    cocktail_shared::signing::enforce(env!("CARGO_BIN_NAME"));
    let mut args = std::env::args();
    let _exe = args.next();
    let first = args.next();
    match first.as_deref() {
        Some("--stdin-bridge") => {
            let pipe = args.next().unwrap_or_default();
            if let Err(e) = cocktail_control::run_stdin_bridge(&pipe) {
                eprintln!("{e:#}");
                std::process::exit(1);
            }
        }
        Some("reset-password") => {
            if let Err(e) = cocktail_control::run_reset_password() {
                eprintln!("{e:#}");
                std::process::exit(1);
            }
        }
        Some("stop-runtime") => {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("tokio runtime");
            if let Err(e) = rt.block_on(cocktail_control::stop_runtime()) {
                eprintln!("{e:#}");
                std::process::exit(1);
            }
            println!("runtime manager stopped");
        }
        _ => {
            let rt = tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
                .expect("tokio runtime");
            if let Err(e) = rt.block_on(cocktail_control::run_plane()) {
                cocktail_shared::logging::emit(
                    cocktail_shared::logfmt::Badge::Fail,
                    "cocktail-control",
                    "control.failed",
                    vec![("error".into(), format!("{e:#}"))],
                );
                std::process::exit(1);
            }
        }
    }
}
