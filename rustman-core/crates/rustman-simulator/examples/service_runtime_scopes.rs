//! Finite independent service state and observation-reset qualification.
#[path = "support/http_peer.rs"]
mod http_peer;
use rustman_application::simulators::local_simulators;
use rustman_protocol_api::HttpMethod;
use rustman_simulator::SimulatorManager;
use rustman_simulator_api::*;
use std::{path::PathBuf, time::Duration};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
async fn query(
    peer: &mut http_peer::Peer,
    address: std::net::SocketAddr,
    query: &str,
) -> Result<serde_json::Value> {
    let (status, body) = peer
        .request(
            HttpMethod::Post,
            format!("http://{address}/graphql"),
            vec![("Content-Type".into(), "application/json".into())],
            serde_json::json!({"query":query}).to_string().into_bytes(),
        )
        .await?;
    assert_eq!(status, 200);
    let result: serde_json::Value = serde_json::from_slice(&body)?;
    assert!(result.get("errors").is_none());
    Ok(result["data"].clone())
}
#[tokio::main]
async fn main() -> Result<()> {
    tokio::time::timeout(Duration::from_secs(30), qualify()).await?
}
async fn qualify() -> Result<()> {
    let (services, _) = local_simulators(SimulatorManager::default());
    let mut config = SimulatorProfile::loopback(SimulatorKind::Graphql);
    let SimulatorConfig::Graphql(graphql) = &mut config.config else {
        unreachable!()
    };
    graphql.initial_counter = 7;
    let first = services.start(config.clone()).await?;
    let second = services.start(config.clone()).await?;
    let http = services
        .start(SimulatorProfile::loopback(SimulatorKind::Http))
        .await?;
    let mut peer = http_peer::Peer::new().await?;
    assert_eq!(
        query(
            &mut peer,
            first.bound_address,
            "mutation { setCounter(value: 99) }"
        )
        .await?["setCounter"],
        99
    );
    assert_eq!(
        query(
            &mut peer,
            second.bound_address,
            "mutation { setCounter(value: 42) }"
        )
        .await?["setCounter"],
        42
    );
    let before = services.runtime_snapshot(first.id.clone()).await?;
    assert!(before.runtime_reset_supported && before.inbound_observations > 0);
    services.clear_observations(first.id.clone()).await?;
    let cleared = services.runtime_snapshot(first.id.clone()).await?;
    assert_eq!(cleared.observation_window, before.observation_window + 1);
    assert_eq!(cleared.inbound_observations, 0);
    assert_eq!(cleared.outbound_observations, 0);
    assert_eq!(cleared.system_observations, 1);
    assert_eq!(cleared.resets, 0);
    assert_eq!(
        query(&mut peer, first.bound_address, "{ counter }").await?["counter"],
        99
    );
    services.reset(first.id.clone()).await?;
    let reset = services.runtime_snapshot(first.id.clone()).await?;
    assert_eq!(reset.resets, 1);
    assert_eq!(reset.observation_window, cleared.observation_window);
    assert!(reset.inbound_observations > 0);
    assert_eq!(
        query(&mut peer, first.bound_address, "{ counter }").await?["counter"],
        7
    );
    assert_eq!(
        query(&mut peer, second.bound_address, "{ counter }").await?["counter"],
        42
    );
    assert_eq!(
        services
            .runtime_snapshot(second.id.clone())
            .await?
            .observation_window,
        0
    );
    let mut occupied = config.clone();
    occupied.bind = first.bound_address;
    assert!(services.start(occupied).await.is_err());
    assert_eq!(services.list().await?.len(), 3);
    services.stop(first.id.clone()).await?;
    assert_eq!(
        query(&mut peer, second.bound_address, "{ counter }").await?["counter"],
        42
    );
    assert_eq!(
        peer.get(format!("http://{}/health", http.bound_address), vec![])
            .await?
            .0,
        200
    );
    assert!(services.clear_observations(first.id).await.is_err());
    assert!(
        services
            .runtime_snapshot(second.id.clone())
            .await?
            .listener_task_finished
            == Some(false)
    );
    let root = PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?)
        .join(format!("service-runtime-scopes-{}", std::process::id()));
    std::fs::create_dir(&root)?;
    std::fs::write(root.join("profile.json"), serde_json::to_vec(&config)?)?;
    let saved: SimulatorProfile =
        serde_json::from_slice(&std::fs::read(root.join("profile.json"))?)?;
    assert_eq!(saved, config);
    assert_eq!(services.list().await?.len(), 2);
    peer.close().await?;
    services.shutdown().await?;
    for address in [
        first.bound_address,
        second.bound_address,
        http.bound_address,
    ] {
        drop(tokio::net::TcpListener::bind(address).await?);
    }
    std::fs::write(
        root.join("result.txt"),
        "PASS: distinct runtime values and observation windows, two same-kind instances plus HTTP, GraphQL reset restores configured counter, counters clear without resetting values, failed bind leaves peers alive, Stop is instance scoped, stale actions rejected, saved config unchanged, shutdown and port rebind. Internal loopback only.\n",
    )?;
    println!(
        "PASS: independent service runtime scopes {}",
        root.display()
    );
    Ok(())
}
