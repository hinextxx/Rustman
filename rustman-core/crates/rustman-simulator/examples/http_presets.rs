//! Exercise application presets and service diagnostics through a real HTTP client.
#[path = "support/http_peer.rs"]
mod peer;
use peer::Peer;
use rustman_application::simulators::presets::{append_http_preset, HttpPreset};
use rustman_simulator::SimulatorManager;
use rustman_simulator_api::*;
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

#[tokio::main]
async fn main() -> Result<()> {
    tokio::time::timeout(Duration::from_secs(20), qualify()).await?
}

async fn qualify() -> Result<()> {
    let root = PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?)
        .join(format!("http-presets-{}", std::process::id()));
    std::fs::create_dir(&root)?;
    let existing = HttpRouteConfig {
        name: "Existing route".into(),
        path: "/api/preset-1".into(),
        method: HttpRouteMethod::Get,
        enabled: true,
        response: HttpResponseConfig {
            body: "unchanged".into(),
            ..Default::default()
        },
    };
    let mut routes = vec![existing.clone()];
    for preset in HttpPreset::ALL {
        routes = append_http_preset(&routes, preset)?;
    }
    assert_eq!(routes[0], existing);
    assert_eq!(routes.len(), 5);
    let config = HttpServerConfig { tls: None, routes };
    let restored: HttpServerConfig = serde_json::from_str(&serde_json::to_string(&config)?)?;
    assert_eq!(restored, config);
    let mut profile = SimulatorProfile::loopback(SimulatorKind::Http);
    profile.config = SimulatorConfig::Http(restored);
    let manager = SimulatorManager::default();
    let mut events = manager.subscribe();
    let SimulatorResult::Started(instance) =
        manager.execute(SimulatorCommand::Start { profile }).await?
    else {
        return Err("Missing HTTP service".into());
    };
    let base = format!("http://{}", instance.bound_address);
    let mut client = Peer::new().await?;
    assert_eq!(
        client.get(format!("{base}/api/preset-1"), vec![]).await?,
        (200, b"unchanged".to_vec())
    );
    assert_eq!(
        client.get(format!("{base}/api/preset-2"), vec![]).await?,
        (200, b"{\"ok\":true}".to_vec())
    );
    let start = Instant::now();
    assert_eq!(
        client.get(format!("{base}/api/preset-3"), vec![]).await?.0,
        200
    );
    assert!(start.elapsed() >= Duration::from_millis(950));
    assert_eq!(
        client.get(format!("{base}/api/preset-4"), vec![]).await?.0,
        503
    );
    for expected in [503, 200, 404] {
        assert_eq!(
            client.get(format!("{base}/api/preset-5"), vec![]).await?.0,
            expected
        );
    }
    assert_eq!(
        client
            .get(format!("{base}/missing-secret-path"), vec![])
            .await?
            .0,
        404
    );
    client.close().await?;
    manager
        .execute(SimulatorCommand::Stop {
            simulator_id: instance.id,
        })
        .await?;
    drop(tokio::net::TcpListener::bind(instance.bound_address).await?);
    let mut summaries = Vec::new();
    while let Ok(Some(event)) =
        tokio::time::timeout(Duration::from_millis(100), events.recv()).await
    {
        if let SimulatorEvent::Traffic { summary, .. } = event {
            summaries.push(summary);
        }
    }
    assert!(summaries
        .iter()
        .any(|s| s.contains("1 matching sequences exhausted")));
    assert!(summaries
        .iter()
        .any(|s| s.contains("no enabled route for this path")));
    assert!(summaries
        .iter()
        .any(|s| s.contains("client receipt unobserved")));
    assert!(!summaries.iter().any(|s| s.contains("missing-secret-path")));
    std::fs::write(root.join("diagnostics.txt"), summaries.join("\n"))?;
    std::fs::write(root.join("result.txt"), "PASS: non-overwriting presets, serialization roundtrip, JSON/delay/error/finite sequence over HTTP, exhausted/fallback diagnostics, stop/rebind\n")?;
    println!("PASS: HTTP presets and diagnostics; {}", root.display());
    Ok(())
}
