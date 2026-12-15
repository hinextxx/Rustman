use rustman_network::{GraphqlAdapter, OAuthClient, WebSocketAdapter};
use rustman_protocol_api::{oauth::*, *};
use rustman_simulator::SimulatorManager;
use rustman_simulator_api::*;
use std::{path::PathBuf, time::Duration};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

fn fixture(name: &str) -> String {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../rustman-network/tests/fixtures/tls")
        .join(name)
        .to_string_lossy()
        .into_owned()
}
fn material(origin: &str) -> TlsClientConfig {
    TlsClientConfig {
        origin: origin.into(),
        ca_pem: Some(std::fs::read(fixture("ca.pem")).unwrap()),
        client_certificate_pem: Some(std::fs::read(fixture("client.pem")).unwrap()),
        client_key_pem: Some(std::fs::read(fixture("client-key.pem")).unwrap().into()),
    }
}

#[tokio::test]
async fn managed_secure_streaming_fixture_supports_oauth_wss_init_and_cleanup() {
    let manager = SimulatorManager::default();
    let mut traffic = manager.subscribe();
    let mut profile = SimulatorProfile::loopback(SimulatorKind::OAuth);
    profile.config = SimulatorConfig::OAuth(Box::new(OAuthServerConfig {
        tls: Some(HttpServerTlsFiles {
            certificate_file: fixture("server.pem"),
            private_key_file: fixture("server-key.pem"),
            client_ca_file: Some(fixture("ca.pem")),
        }),
        subscription_tenant: "acme".into(),
        ..Default::default()
    }));
    let SimulatorResult::Started(instance) = manager
        .execute(SimulatorCommand::Start { profile })
        .await
        .unwrap()
    else {
        panic!("fixture did not start")
    };
    let endpoint = |name: &str| {
        instance
            .endpoints
            .iter()
            .find(|e| e.name == name)
            .unwrap()
            .uri
            .clone()
    };
    let base = endpoint("Base URL");
    assert!(base.starts_with("https://"));
    assert!(endpoint("Protected WebSocket").starts_with("wss://"));
    let tokens = OAuthClient::default()
        .exchange(
            OAuthTokenRequest {
                operation: OAuthOperation::Acquire,
                config: OAuthConfig {
                    client_id: "rustman-cc".into(),
                    token_url: endpoint("Token"),
                    resource_origin: base.clone(),
                    ..Default::default()
                },
                client_secret: Some("rustman-secret".to_string().into()),
                connection: HttpConnectionConfig {
                    tls: Some(material(&base)),
                    follow_redirects: false,
                    timeout_ms: 3000,
                    store_received_cookies: false,
                    http_proxy: None,
                    https_proxy: None,
                    accept_invalid_certificates: false,
                    accept_invalid_hostnames: false,
                    max_response_bytes: 16384,
                },
            },
            CancellationToken::new(),
        )
        .await
        .unwrap();
    let header = vec![(
        "Authorization".into(),
        format!("Bearer {}", tokens.access_token.as_str()),
    )];
    let security = HttpSecurityConfig {
        tls: Some(material(&base)),
        ..Default::default()
    };
    let (tx, mut rx) = mpsc::channel(64);
    let mut websocket = WebSocketAdapter::default();
    let id = SessionId::new("managed-wss").unwrap();
    let config = WebSocketConnectionConfig {
        security: security.clone(),
        url: endpoint("Protected WebSocket"),
        headers: header.clone(),
        subprotocols: vec![],
        timeout_ms: 3000,
        accept_invalid_certificates: false,
        accept_invalid_hostnames: false,
        max_message_bytes: 4096,
    };
    let mut denied = config.clone();
    denied.headers.clear();
    assert!(
        websocket
            .connect(id.clone(), ProtocolConfig::WebSocket(denied), tx.clone())
            .await
            .unwrap_err()
            .user_message()
            .contains("401")
    );
    websocket
        .connect(
            id.clone(),
            ProtocolConfig::WebSocket(config.clone()),
            tx.clone(),
        )
        .await
        .unwrap();
    websocket
        .execute(
            &id,
            ProtocolOperation::WebSocketSend {
                message: WebSocketMessage::Text("protected-echo".into()),
            },
            tx.clone(),
        )
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if matches!(rx.recv().await, Some(ProtocolEvent::MessageReceived { payload, .. }) if payload == b"protected-echo") { break; }
        }
    }).await.unwrap();
    let mut graphql = GraphqlAdapter::default();
    let gid = SessionId::new("managed-secure-subscription").unwrap();
    let mut connection = GraphqlConnectionConfig {
        connection_init: None,
        security,
        operation_timeout_ms: 3000,
        url: endpoint("GraphQL endpoint"),
        headers: header.clone(),
    };
    graphql
        .connect(
            gid.clone(),
            ProtocolConfig::Graphql(connection.clone()),
            tx.clone(),
        )
        .await
        .unwrap();
    let operation = |connection: GraphqlConnectionConfig| ProtocolOperation::GraphqlSubscription {
        connection: Some(connection),
        query: "subscription { ticks(count: 2, intervalMs: 10) { sequence } }".into(),
        variables: serde_json::json!({}),
        operation_name: None,
        headers: header.clone(),
    };
    assert!(
        graphql
            .execute(&gid, operation(connection.clone()), tx.clone())
            .await
            .is_err()
    );
    connection.connection_init = Some(serde_json::json!({"tenant":"acme"}));
    graphql
        .execute(&gid, operation(connection), tx.clone())
        .await
        .unwrap();
    let mut messages = 0;
    while let Ok(event) = rx.try_recv() {
        if matches!(
            event,
            ProtocolEvent::MessageReceived {
                kind: ProtocolKind::Graphql,
                ..
            }
        ) {
            messages += 1;
        }
    }
    assert_eq!(messages, 2);
    manager
        .execute(SimulatorCommand::Reset {
            simulator_id: instance.id.clone(),
        })
        .await
        .unwrap();
    websocket.disconnect(&id, tx.clone()).await.unwrap();
    assert!(
        websocket
            .connect(id, ProtocolConfig::WebSocket(config), tx.clone())
            .await
            .unwrap_err()
            .user_message()
            .contains("401")
    );
    graphql.shutdown(tx.clone()).await.unwrap();
    websocket.shutdown(tx).await.unwrap();
    let mut count = 0;
    while let Ok(Some(event)) =
        tokio::time::timeout(Duration::from_millis(20), traffic.recv()).await
    {
        if let SimulatorEvent::Traffic { summary, .. } = event {
            count += 1;
            for secret in [
                tokens.access_token.as_str(),
                "rustman-secret",
                "protected-echo",
            ] {
                assert!(!summary.contains(secret));
            }
        }
    }
    assert!(count > 8);
    tokio::time::timeout(
        Duration::from_secs(5),
        manager.execute(SimulatorCommand::Stop {
            simulator_id: instance.id,
        }),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(
        tokio::net::TcpStream::connect(instance.bound_address)
            .await
            .is_err()
    );
}
