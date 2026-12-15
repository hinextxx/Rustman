//! Explicit loopback-only authentication acceptance fixture.
#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let port = std::env::args()
        .nth(1)
        .map(|p| p.parse::<u16>())
        .transpose()?
        .unwrap_or(0);
    let fixture = rustman_simulator::oauth_fixture::OAuthFixture::start(port).await?;
    println!("Development-only OAuth fixture: {}", fixture.base_url);
    println!("CC client: rustman-cc / rustman-secret; PKCE client: rustman-desktop (no secret)");
    tokio::signal::ctrl_c().await?;
    fixture.shutdown().await;
    Ok(())
}
