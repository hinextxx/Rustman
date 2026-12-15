//! Raw TCP TLS against Rustman's independent HTTPS fixture, using public adapters.
#[path = "support/tcp_tls_service.rs"]
mod service;
use anyhow::{Context, Result, ensure};
use rustman_application::{protocol::*, simulator::*};
use rustman_infrastructure::simulator::assemble_local_simulators;
use rustman_network::TcpAdapter;
use std::{num::NonZeroUsize, path::PathBuf, time::Duration};
use tokio::sync::mpsc;

fn material(address: &str, identity: bool) -> TlsClientConfig {
    TlsClientConfig {
        origin: format!("tcps://{address}"),
        ca_pem: Some(include_bytes!("../rustman-core/crates/rustman-network/tests/fixtures/tls/ca.pem").to_vec()),
        client_certificate_pem: identity.then(|| include_bytes!("../rustman-core/crates/rustman-network/tests/fixtures/tls/client.pem").to_vec()),
        client_key_pem: identity.then(|| include_bytes!("../rustman-core/crates/rustman-network/tests/fixtures/tls/client-key.pem").to_vec().into()),
    }
}
async fn exchange(config: ProtocolConfig) -> Result<Vec<u8>> {
    let (tx, mut rx) = mpsc::channel(64);
    let mut client = TcpAdapter::default();
    let id = SessionId::new("tcp-tls-fixture")?;
    let result = async {
        client.connect(id.clone(), config, tx.clone()).await?;
        client.execute(&id, ProtocolOperation::TcpSend { payload: b"GET /health HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n".to_vec() }, tx.clone()).await?;
        let mut bytes = vec![];
        loop {
            match tokio::time::timeout(Duration::from_secs(3), rx.recv()).await?.context("events closed")? {
                ProtocolEvent::MessageReceived { payload, .. } => bytes.extend(payload),
                ProtocolEvent::ConnectionStateChanged { state: ConnectionState::Disconnected, .. } => break,
                ProtocolEvent::Error { message, .. } => anyhow::bail!(message),
                _ => {}
            }
        }
        ensure!(bytes.starts_with(b"HTTP/1.1 200"), "verified TLS HTTP response");
        Ok(bytes)
    }.await;
    client.shutdown(tx).await?;
    result
}
#[tokio::main]
async fn main() -> Result<()> { tokio::time::timeout(Duration::from_secs(60), qualify()).await? }
async fn qualify() -> Result<()> {
    let root = PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?).join(format!("tcp-tls-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root)?;
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("rustman-core/crates/rustman-network/tests/fixtures/tls");
    let (services, _) = assemble_local_simulators(NonZeroUsize::new(1).unwrap());
    for identity in [false, true] {
        let mut profile = SimulatorProfile::loopback(SimulatorKind::Http);
        let SimulatorConfig::Http(config) = &mut profile.config else { unreachable!() };
        config.tls = Some(HttpServerTlsFiles {
            certificate_file: fixture.join("server.pem").display().to_string(),
            private_key_file: fixture.join("server-key.pem").display().to_string(),
            client_ca_file: identity.then(|| fixture.join("ca.pem").display().to_string()),
        });
        let server = services.start(profile).await?;
        let endpoint = server.endpoints.first().context("endpoint")?.uri.clone();
        let address = endpoint.trim_start_matches("https://").trim_end_matches('/').to_string();
        let socket = TcpConnectionConfig { address: address.clone(), timeout_ms: 2000 };
        let result = async {
            let config = ProtocolConfig::TcpTls { socket: socket.clone(), tls: Some(material(&address, identity)) };
            exchange(config).await?;
            ensure!(exchange(ProtocolConfig::TcpTls { socket: socket.clone(), tls: None }).await.is_err(), "unknown private CA fails closed");
            if identity { ensure!(exchange(ProtocolConfig::TcpTls { socket: socket.clone(), tls: Some(material(&address, false)) }).await.is_err(), "missing client identity rejected"); }
            let mut wrong = material(&address, identity); wrong.origin = "tcps://localhost:1".into();
            ensure!(TcpAdapter::default().validate_config(&ProtocolConfig::TcpTls { socket, tls: Some(wrong) }).is_err());
            Ok::<_, anyhow::Error>(())
        }.await;
        services.stop(server.id).await?;
        result?;
    }
    service::qualify(&services, &fixture).await?;
    services.shutdown().await?;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?.to_string();
    let (tx, _events) = mpsc::channel(8);
    let mut client = TcpAdapter::default();
    let config = ProtocolConfig::TcpTls { socket: TcpConnectionConfig { address: address.clone(), timeout_ms: 1000 }, tls: Some(material(&address, false)) };
    let error = tokio::time::timeout(Duration::from_secs(5), client.connect(SessionId::new("timeout")?, config, tx.clone())).await?.expect_err("stalled handshake must time out");
    ensure!(matches!(error, ProtocolError::Transport(ref message) if message.contains("handshake timed out")), "expected handshake timeout, got {error}");
    // Discard the timed-out peer, then cancel only after a new peer sees TLS bytes.
    drop(listener.accept().await?.0);
    let config = ProtocolConfig::TcpTls { socket: TcpConnectionConfig { address: address.clone(), timeout_ms: 10_000 }, tls: Some(material(&address, false)) };
    let id = SessionId::new("cancel")?;
    let mut pending = Box::pin(client.connect(id.clone(), config, tx.clone()));
    let mut peer = tokio::select! {
        result = &mut pending => anyhow::bail!("Handshake completed before cancellation barrier: {result:?}"),
        peer = async {
            use tokio::io::AsyncReadExt;
            let (mut peer, _) = listener.accept().await?;
            let mut byte = [0]; peer.read_exact(&mut byte).await?;
            ensure!(byte[0] == 22, "expected TLS handshake record");
            Ok::<_, anyhow::Error>(peer)
        } => peer?,
    };
    drop(pending);
    use tokio::io::AsyncReadExt;
    let mut remainder = vec![];
    let closed = tokio::time::timeout(Duration::from_secs(3), (&mut peer).take(65_537).read_to_end(&mut remainder)).await?;
    ensure!(closed.is_ok() || closed.as_ref().is_err_and(|e| e.kind() == std::io::ErrorKind::ConnectionReset));
    ensure!(remainder.len() <= 65_536, "bounded handshake drain");
    ensure!(matches!(client.execute(&id, ProtocolOperation::TcpSend { payload: vec![1] }, tx.clone()).await, Err(ProtocolError::SessionNotFound(_))));
    client.shutdown(tx).await?;
    std::fs::write(root.join("receipt.json"), b"{\"result\":\"passed\",\"tls\":true,\"mtls\":true,\"tcp_service_policies_and_rebind\":true,\"unknown_ca_rejected\":true,\"scope_mismatch_rejected\":true,\"handshake_timeout_and_cancellation\":true}")?;
    println!("TCP TLS passed: {}", root.display()); Ok(())
}
