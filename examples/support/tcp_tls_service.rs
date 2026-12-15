//! Independent encrypted socket service policies and lifecycle qualification.
use super::*;
use rustman_application::simulators::LocalSimulators;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

pub async fn qualify(services: &LocalSimulators, fixture: &std::path::Path) -> Result<()> {
    for identity in [false, true] {
        for mode in ["echo", "fixed", "no_response", "close_after_read"] {
            let mut profile = SimulatorProfile::loopback(SimulatorKind::Tcp);
            let SimulatorConfig::Tcp(config) = &mut profile.config else { unreachable!() };
            config.response_mode = mode.into();
            config.response_hex = "00ff80".into();
            config.tls = Some(HttpServerTlsFiles {
                certificate_file: fixture.join("server.pem").display().to_string(),
                private_key_file: fixture.join("server-key.pem").display().to_string(),
                client_ca_file: identity.then(|| fixture.join("ca.pem").display().to_string()),
            });
            let server = services.start(profile.clone()).await?;
            let address = server.bound_address.to_string();
            ensure!(server.endpoints[0].uri == format!("tcps://{address}"));
            let (tx, mut rx) = mpsc::channel(64);
            let mut client = TcpAdapter::default();
            let id = SessionId::new("tcp-service-tls")?;
            let result = async {
                client.connect(id.clone(), ProtocolConfig::TcpTls {
                    socket: TcpConnectionConfig { address: address.clone(), timeout_ms: 1000 },
                    tls: Some(material(&address, identity)),
                }, tx.clone()).await?;
                client.execute(&id, ProtocolOperation::TcpSend { payload: vec![0, 254, 129] }, tx.clone()).await?;
                let receive = async {
                    loop {
                        match rx.recv().await.context("events ended")? {
                            ProtocolEvent::MessageReceived { payload, .. } => return Ok(Some(payload)),
                            ProtocolEvent::ConnectionStateChanged { state: ConnectionState::Disconnected, .. } => return Ok(None),
                            ProtocolEvent::Error { message, .. } => anyhow::bail!(message),
                            _ => {}
                        }
                    }
                };
                match mode {
                    "echo" | "fixed" => {
                        let payload = tokio::time::timeout(Duration::from_secs(2), receive).await??.context("early close")?;
                        ensure!(payload == if mode == "echo" { vec![0, 254, 129] } else { vec![0, 255, 128] });
                    }
                    "no_response" => ensure!(tokio::time::timeout(Duration::from_millis(100), receive).await.is_err()),
                    _ => ensure!(tokio::time::timeout(Duration::from_secs(2), receive).await??.is_none()),
                }
                // Plaintext peers cannot reach a configured TLS response policy.
                let mut plain = tokio::net::TcpStream::connect(&address).await?;
                plain.write_all(b"plaintext is not TLS").await?;
                let mut bytes = [0; 32];
                let response = tokio::time::timeout(Duration::from_secs(4), plain.read(&mut bytes)).await?;
                if let Ok(count) = response {
                    ensure!(count == 0 || (count >= 3 && bytes[0] == 21 && bytes[1] == 3), "only TLS alerts may precede handshake rejection");
                }
                Ok::<_, anyhow::Error>(())
            }.await;
            services.stop(server.id).await?;
            client.shutdown(tx).await?;
            result?;
            profile.bind = server.bound_address;
            let rebound = services.start(profile).await?;
            ensure!(rebound.bound_address == server.bound_address);
            services.stop(rebound.id).await?;
        }
    }
    let mut udp = SimulatorProfile::loopback(SimulatorKind::Udp);
    let SimulatorConfig::Udp(config) = &mut udp.config else { unreachable!() };
    config.tls = Some(HttpServerTlsFiles { certificate_file: fixture.join("server.pem").display().to_string(), private_key_file: fixture.join("server-key.pem").display().to_string(), client_ca_file: None });
    ensure!(udp.validate().is_err(), "TLS cannot silently become UDP plaintext");
    Ok(())
}
