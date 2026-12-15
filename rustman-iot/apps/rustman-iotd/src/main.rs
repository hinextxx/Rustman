use std::sync::Arc;

use rustman_iotd::{serve, Backend};
use tokio::io::BufReader;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::from_default_env())
        .with_writer(std::io::stderr)
        .init();

    let backend = Arc::new(Backend::new().await);
    let serving = serve(
        backend.clone(),
        BufReader::new(tokio::io::stdin()),
        tokio::io::stdout(),
    );
    tokio::select! {
        result = serving => result?,
        result = tokio::signal::ctrl_c() => result?,
    }
    backend.shutdown().await;
    Ok(())
}
