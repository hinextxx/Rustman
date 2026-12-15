//! Bounded internal loopback evidence, not external-peer qualification.
use rustman_application::{
    coap::{CoapService, inspection::RetainedResponse},
    domain::{
        ExecutionId,
        request::{CoapDefinition, CoapMethod, PayloadEncoding},
    },
    protocol::coap::CoapResponse,
    simulator::{SimulatorConfig, SimulatorKind, SimulatorProfile},
    simulators::LocalSimulators,
};
use rustman_network::coap::CoapClient;
use std::{path::PathBuf, time::Duration};
use tokio_util::sync::CancellationToken;
type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

#[tokio::main]
async fn main() -> Result<()> {
    tokio::time::timeout(Duration::from_secs(45), qualify()).await?
}

async fn qualify() -> Result<()> {
    let root = PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?)
        .join("coap-binary-loopback")
        .join(ExecutionId::new().to_string());
    if !root.starts_with(std::path::PathBuf::from(std::env::var("RUSTMAN_WORK_DIR")?).canonicalize()?) {
        return Err("Artifacts must stay under workonmac".into());
    }
    std::fs::create_dir_all(&root)?;
    let services = rustman_runner_host::local_fixtures();
    let profile = SimulatorProfile::loopback(SimulatorKind::Coap);
    assert!(matches!(profile.config, SimulatorConfig::Coap(_)));
    let instance = services.start(profile).await?;
    let client = CoapService::new(CoapClient::new(tokio::runtime::Handle::current()));
    let request = CoapDefinition {
        url: format!("coap://{}/hello", instance.bound_address),
        timeout_ms: 5000,
        ..Default::default()
    };
    let result = exercise(&client, &services, instance.id, request).await;
    client.shutdown().await;
    services.shutdown().await?;
    drop(tokio::net::UdpSocket::bind(instance.bound_address).await?);
    result?;
    std::fs::write(
        root.join("result.txt"),
        "PASS: binary/empty/blockwise PUT+GET, Content-Format, exact retained bytes, reset, binary Observe, cancellation and UDP listener release\n",
    )?;
    println!("PASS: CoAP binary loopback {}", root.display());
    Ok(())
}

async fn exercise(
    client: &CoapService,
    services: &LocalSimulators,
    id: rustman_application::simulator::SimulatorId,
    request: CoapDefinition,
) -> Result<()> {
    for bytes in [
        vec![0, 255, 128, 10],
        Vec::new(),
        (0_u8..=255).cycle().take(8192).collect(),
    ] {
        let response = client
            .exchange(
                CoapDefinition {
                    method: CoapMethod::Put,
                    payload: bytes.clone(),
                    payload_encoding: PayloadEncoding::Hex,
                    content_format: Some(42),
                    ..request.clone()
                },
                CancellationToken::new(),
            )
            .await?;
        assert_eq!(response.code, "2.04");
        let response = client
            .exchange(request.clone(), CancellationToken::new())
            .await?;
        assert_eq!(response.payload, bytes);
        assert!(
            response
                .options
                .iter()
                .any(|(id, value)| *id == 12 && value == &[42])
        );
        assert_eq!(RetainedResponse::new(response).response.payload, bytes);
    }
    services.reset(id).await?;
    let (tx, mut rx) = tokio::sync::mpsc::channel::<CoapResponse>(4);
    let stop = CancellationToken::new();
    let observing = client.clone();
    let observe_request = request.clone();
    let token = stop.clone();
    let job = tokio::spawn(async move { observing.observe(observe_request, token, tx).await });
    let first = tokio::time::timeout(Duration::from_secs(2), rx.recv())
        .await?
        .ok_or("missing first notification")?;
    assert_eq!(first.payload, b"Hello from Rustman");
    client
        .exchange(
            CoapDefinition {
                method: CoapMethod::Put,
                payload: vec![0, 255, 128, 10],
                content_format: Some(42),
                ..request
            },
            CancellationToken::new(),
        )
        .await?;
    let next = tokio::time::timeout(Duration::from_secs(2), rx.recv())
        .await?
        .ok_or("missing binary notification")?;
    assert_eq!(next.payload, [0, 255, 128, 10]);
    stop.cancel();
    assert!(
        tokio::time::timeout(Duration::from_secs(2), job)
            .await??
            .is_err()
    );
    Ok(())
}
