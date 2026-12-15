//! Session privacy/retention and route independence through real HTTP.
#[path = "support/http_peer.rs"]
mod peer;
use peer::Peer;
use rustman_protocol_api::HttpMethod;
use rustman_simulator::SimulatorManager;
use rustman_simulator_api::*;
use std::time::Duration;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
async fn inspect(
    manager: &SimulatorManager,
    id: &SimulatorId,
    action: HttpInspectionAction,
) -> Result<HttpInspectionSnapshot> {
    match manager
        .execute(SimulatorCommand::InspectHttp {
            simulator_id: id.clone(),
            action,
        })
        .await?
    {
        SimulatorResult::HttpInspection(snapshot) => Ok(snapshot),
        _ => Err("Missing inspection".into()),
    }
}
async fn qualify() -> Result<()> {
    let manager = SimulatorManager::default();
    let mut profile = SimulatorProfile::loopback(SimulatorKind::Http);
    profile.config = SimulatorConfig::Http(HttpServerConfig {
        tls: None,
        routes: vec![
            HttpRouteConfig {
                enabled: true,
                name: "Sequence".into(),
                method: HttpRouteMethod::Post,
                path: "/sequence".into(),
                response: HttpResponseConfig {
                    sequence: vec![
                        HttpSequenceStep {
                            status: 201,
                            body: "first".into(),
                            delay_ms: 0,
                        },
                        HttpSequenceStep {
                            status: 202,
                            body: "second".into(),
                            delay_ms: 0,
                        },
                    ],
                    ..Default::default()
                },
            },
            HttpRouteConfig {
                enabled: true,
                name: "Observer capacity".into(),
                method: HttpRouteMethod::Get,
                path: "/observer-wait".into(),
                response: HttpResponseConfig {
                    body: "complete".into(),
                    delay_ms: 2000,
                    ..Default::default()
                },
            },
        ],
    });
    let SimulatorResult::Started(service) = manager
        .execute(SimulatorCommand::Start {
            profile: profile.clone(),
        })
        .await?
    else {
        return Err("Missing service".into());
    };
    let base = format!("http://{}", service.bound_address);
    let mut peer = Peer::new().await?;
    let headers = ["authorization", "cookie", "x-api-key", "x-custom-secret"]
        .into_iter()
        .map(|key| (key.into(), "PRIVATE-MARKER".into()))
        .collect();
    assert_eq!(
        peer.request(
            HttpMethod::Post,
            format!("{base}/sequence?token=PRIVATE-MARKER"),
            headers,
            b"BODY-SECRET".to_vec()
        )
        .await?
        .0,
        201
    );
    let metadata = inspect(&manager, &service.id, HttpInspectionAction::Snapshot).await?;
    assert!(!metadata.body_capture && metadata.observations.len() == 1);
    assert!(metadata.observations[0].body_prefix_hex.is_none());
    assert!(metadata.observations[0].query_omitted);
    let json = serde_json::to_string(&metadata)?;
    assert!(!json.contains("PRIVATE-MARKER") && !json.contains("BODY-SECRET"));
    assert_eq!(metadata.observations[0].observed_body_bytes, 11);
    assert!(inspect(&manager, &service.id, HttpInspectionAction::Clear)
        .await?
        .observations
        .is_empty());
    inspect(
        &manager,
        &service.id,
        HttpInspectionAction::SetBodyCapture(true),
    )
    .await?;
    assert_eq!(
        peer.request(
            HttpMethod::Post,
            format!("{base}/sequence"),
            Vec::new(),
            b"body".to_vec()
        )
        .await?
        .0,
        202,
        "Inspection cannot reset or advance response sequences"
    );
    let headers = (0..40)
        .map(|i| (format!("x-private-{i}"), "PRIVATE-MARKER".into()))
        .collect();
    let payload = vec![b'z'; 9000];
    let response = peer
        .request(
            HttpMethod::Post,
            format!("{base}/echo"),
            headers,
            payload.clone(),
        )
        .await?;
    let echo: serde_json::Value = serde_json::from_slice(&response.1)?;
    assert_eq!(echo["body"].as_str().unwrap().as_bytes(), payload);
    let captured = inspect(&manager, &service.id, HttpInspectionAction::Snapshot).await?;
    let row = captured.observations.last().unwrap();
    assert_eq!(row.observed_body_bytes, 9000);
    assert_eq!(
        hex::decode(row.body_prefix_hex.as_ref().unwrap())?,
        payload[..8192]
    );
    assert!(row.body_truncated && row.metadata_truncated);
    assert!(!serde_json::to_string(row)?.contains("PRIVATE-MARKER"));
    for _ in 0..70 {
        assert_eq!(peer.get(format!("{base}/health"), Vec::new()).await?.0, 200);
    }
    let bounded = inspect(&manager, &service.id, HttpInspectionAction::Snapshot).await?;
    assert_eq!(bounded.observations.len(), 64);
    assert_eq!(bounded.evicted, 8);
    assert!(serde_json::to_vec(&bounded)?.len() < 512 * 1024);
    for _ in 0..40 {
        peer.request(
            HttpMethod::Post,
            format!("{base}/echo"),
            Vec::new(),
            payload.clone(),
        )
        .await?;
    }
    let byte_bounded = inspect(&manager, &service.id, HttpInspectionAction::Snapshot).await?;
    assert!(byte_bounded.observations.len() < 64 && byte_bounded.evicted > bounded.evicted);
    assert!(serde_json::to_vec(&byte_bounded)?.len() < 512 * 1024);
    let off = inspect(
        &manager,
        &service.id,
        HttpInspectionAction::SetBodyCapture(false),
    )
    .await?;
    assert!(!off.body_capture && off.observations.is_empty());
    peer.get(format!("{base}/health"), Vec::new()).await?;
    assert!(
        inspect(&manager, &service.id, HttpInspectionAction::Snapshot)
            .await?
            .observations[0]
            .body_prefix_hex
            .is_none()
    );
    // Keep all observation permits occupied without blocking the service itself.
    let mut events = manager.subscribe();
    let mut pending = Vec::new();
    for _ in 0..32 {
        let mut socket = TcpStream::connect(service.bound_address).await?;
        socket
            .write_all(
                b"GET /observer-wait HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
            )
            .await?;
        pending.push(socket);
    }
    tokio::time::timeout(Duration::from_secs(5), async {
        let mut received = 0;
        while let Some(event) = events.recv().await {
            if matches!(event, SimulatorEvent::Traffic { direction: TrafficDirection::ClientToServer, ref summary, .. } if summary.contains("/observer-wait")) {
                received += 1;
                if received == 32 { return; }
            }
        }
        panic!("Missing observer admission events");
    }).await.map_err(|_| "Timed out waiting for 32 HTTP route admissions")?;
    assert_eq!(peer.get(format!("{base}/health"), Vec::new()).await?.0, 200);
    assert_eq!(
        inspect(&manager, &service.id, HttpInspectionAction::Snapshot)
            .await?
            .skipped,
        1
    );
    inspect(&manager, &service.id, HttpInspectionAction::Clear).await?;
    for mut socket in pending {
        let mut response = Vec::new();
        tokio::time::timeout(Duration::from_secs(5), socket.read_to_end(&mut response)).await??;
        assert!(response.starts_with(b"HTTP/1.1 200"));
    }
    assert!(
        inspect(&manager, &service.id, HttpInspectionAction::Snapshot)
            .await?
            .observations
            .is_empty(),
        "Clear must fence in-flight observations"
    );
    // Exercise a genuine chunked body with trailers through upstream frame mapping.
    let mut chunked = TcpStream::connect(service.bound_address).await?;
    chunked.write_all(b"POST /echo HTTP/1.1\r\nHost: localhost\r\nTransfer-Encoding: chunked\r\nTrailer: X-Fixture\r\nConnection: close\r\n\r\n5\r\nhello\r\n0\r\nX-Fixture: terminal\r\n\r\n").await?;
    let mut response = Vec::new();
    chunked.read_to_end(&mut response).await?;
    assert!(response.starts_with(b"HTTP/1.1 200"));
    let observation = inspect(&manager, &service.id, HttpInspectionAction::Snapshot).await?;
    assert_eq!(observation.observations.len(), 1);
    assert_eq!(observation.observations[0].observed_body_bytes, 5);
    peer.close().await?;
    manager
        .execute(SimulatorCommand::Stop {
            simulator_id: service.id.clone(),
        })
        .await?;
    assert!(
        inspect(&manager, &service.id, HttpInspectionAction::Snapshot)
            .await
            .is_err()
    );
    let SimulatorResult::Started(fresh) =
        manager.execute(SimulatorCommand::Start { profile }).await?
    else {
        return Err("Missing replacement".into());
    };
    let empty = inspect(&manager, &fresh.id, HttpInspectionAction::Snapshot).await?;
    assert!(!empty.body_capture && empty.observations.is_empty());
    manager
        .execute(SimulatorCommand::Stop {
            simulator_id: fresh.id,
        })
        .await?;
    println!("PASS: HTTP privacy default, explicit prefix capture, transparent chunked body/trailers, header/query masking, truncation/eviction, 32-observer saturation without service rejection, Clear fences in-flight observations, no sequence mutation, instance isolation");
    Ok(())
}
#[tokio::main]
async fn main() -> Result<()> {
    tokio::time::timeout(Duration::from_secs(30), qualify()).await?
}
