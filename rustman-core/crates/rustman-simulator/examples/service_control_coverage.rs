//! Finite control-plane qualification, not protocol conformance or native UI evidence.
use rustman_application::simulators::{
    coverage::service_coverage, local_simulators, runtime_reset_scope,
};
use rustman_simulator::SimulatorManager;
use rustman_simulator_api::{SimulatorKind, SimulatorProfile};
use std::{num::NonZeroUsize, path::PathBuf, time::Duration};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

#[tokio::main]
async fn main() -> Result<()> {
    tokio::time::timeout(Duration::from_secs(60), qualify()).await?
}
async fn qualify() -> Result<()> {
    let root = PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?);
    if !root.starts_with(std::path::PathBuf::from(std::env::var("RUSTMAN_WORK_DIR")?).canonicalize()?) {
        return Err("Isolated acceptance root required".into());
    }
    let directory = root.join(format!("service-control-coverage-{}", std::process::id()));
    std::fs::create_dir(&directory)?;
    let worker = std::env::var_os("RUSTMAN_SIM_EXE").ok_or("Set shared dev RUSTMAN_SIM_EXE")?;
    let (services, _) = local_simulators(SimulatorManager::with_worker_executable(
        NonZeroUsize::new(16).unwrap(),
        worker,
    ));
    let mut instances = Vec::new();
    let mut evidence = Vec::new();
    for kind in [
        SimulatorKind::Http,
        SimulatorKind::Graphql,
        SimulatorKind::WebSocket,
        SimulatorKind::Sse,
        SimulatorKind::SocketIo,
        SimulatorKind::Mqtt,
        SimulatorKind::Tcp,
        SimulatorKind::Udp,
        SimulatorKind::OAuth,
        SimulatorKind::Grpc,
        SimulatorKind::Coap,
    ] {
        let claims = service_coverage(kind);
        let instance = services.start(SimulatorProfile::loopback(kind)).await?;
        let snapshot = services.runtime_snapshot(instance.id.clone()).await?;
        let reset = runtime_reset_scope(kind).is_some();
        assert_eq!(
            snapshot.runtime_reset_supported,
            reset,
            "{} reset claim",
            kind.label()
        );
        assert_eq!(services.reset(instance.id.clone()).await.is_ok(), reset);
        assert_eq!(
            services.live_peers(instance.id.clone()).await.is_ok(),
            claims.manual_events,
            "{} manual event inventory claim",
            kind.label()
        );
        services.clear_observations(instance.id.clone()).await?;
        assert_eq!(
            services
                .runtime_snapshot(instance.id.clone())
                .await?
                .observation_window,
            1
        );
        assert!(instance.bound_address.ip().is_loopback());
        assert!(!instance.endpoints.is_empty());
        evidence.push(serde_json::json!({
            "protocol": kind.label(), "bind": instance.bound_address,
            "runtime_reset": reset, "manual_events": claims.manual_events,
            "experimental": claims.experimental, "scope": claims.description(),
        }));
        instances.push(instance);
    }
    assert_eq!(services.list().await?.len(), 11);
    for (index, instance) in instances.iter().enumerate() {
        services.stop(instance.id.clone()).await?;
        assert!(
            services
                .runtime_snapshot(instance.id.clone())
                .await
                .is_err()
        );
        assert_eq!(services.list().await?.len(), 10 - index);
        if matches!(
            instance.profile.kind,
            SimulatorKind::Udp | SimulatorKind::Coap
        ) {
            drop(tokio::net::UdpSocket::bind(instance.bound_address).await?);
        } else {
            drop(tokio::net::TcpListener::bind(instance.bound_address).await?);
        }
    }
    services.shutdown().await?;
    std::fs::write(
        directory.join("coverage.json"),
        serde_json::to_vec_pretty(&evidence)?,
    )?;
    std::fs::write(
        directory.join("result.txt"),
        "PASS: 11 independent service instances, actual reset/inventory capabilities match visible controls, observation clearing, scoped Stop, stale runtime rejection, every port rebound; control-plane evidence only\n",
    )?;
    println!("PASS: service control coverage {}", directory.display());
    Ok(())
}
