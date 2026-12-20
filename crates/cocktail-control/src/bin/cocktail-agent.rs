#[tokio::main]
async fn main() -> anyhow::Result<()> {
    cocktail_shared::signing::enforce(env!("CARGO_BIN_NAME"));
    cocktail_control::agent_runtime::run_agent().await
}
