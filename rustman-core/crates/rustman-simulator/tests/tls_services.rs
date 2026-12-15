use rustman_network::HttpAdapter;
use rustman_protocol_api::{
    HttpBodyPayload, HttpConnectionConfig, HttpMethod, TlsClientConfig, ProtocolAdapter,
    ProtocolConfig, ProtocolEvent, ProtocolOperation, SessionId,
};
use rustman_simulator::SimulatorManager;
use rustman_simulator_api::*;
use std::{path::PathBuf, time::Duration};
use tokio::sync::mpsc;

fn fixture(name: &str) -> String {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../rustman-network/tests/fixtures/tls")
        .join(name)
        .to_string_lossy()
        .into_owned()
}
fn server_config(cert: &str, mtls: bool) -> HttpServerConfig {
    HttpServerConfig {
        routes: vec![],
        tls: Some(HttpServerTlsFiles {
            certificate_file: fixture(&format!("{cert}.pem")),
            private_key_file: fixture(&format!("{cert}-key.pem")),
            client_ca_file: mtls.then(|| fixture("ca.pem")),
        }),
    }
}
async fn start(config: HttpServerConfig) -> (SimulatorManager, SimulatorInstance, String) {
    let manager = SimulatorManager::default();
    let mut profile = SimulatorProfile::loopback(SimulatorKind::Http);
    profile.config = SimulatorConfig::Http(config);
    let SimulatorResult::Started(instance) = manager
        .execute(SimulatorCommand::Start { profile })
        .await
        .unwrap()
    else {
        panic!("expected started");
    };
    let base = instance
        .endpoints
        .iter()
        .find(|e| e.name == "Base URL")
        .unwrap()
        .uri
        .clone();
    assert!(base.starts_with("https://"));
    (manager, instance, base)
}
async fn stop(manager: SimulatorManager, instance: SimulatorInstance) {
    let address = instance.bound_address;
    tokio::time::timeout(
        Duration::from_secs(5),
        manager.execute(SimulatorCommand::Stop {
            simulator_id: instance.id,
        }),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(tokio::net::TcpStream::connect(address).await.is_err());
}
fn material(origin: &str, identity: Option<&str>) -> TlsClientConfig {
    TlsClientConfig {
        origin: origin.into(),
        ca_pem: Some(include_bytes!("../../rustman-network/tests/fixtures/tls/ca.pem").to_vec()),
        client_certificate_pem: identity
            .map(|name| std::fs::read(fixture(&format!("{name}.pem"))).unwrap()),
        client_key_pem: identity.map(|name| {
            std::fs::read(fixture(&format!("{name}-key.pem")))
                .unwrap()
                .into()
        }),
    }
}
async fn request(url: &str, tls: Option<TlsClientConfig>, timeout_ms: u32) -> Result<String, String> {
    let mut adapter = HttpAdapter::default();
    let id = SessionId::new("tls-test").unwrap();
    let (tx, mut rx) = mpsc::channel(32);
    let config = HttpConnectionConfig {
        tls,
        follow_redirects: true,
        timeout_ms,
        store_received_cookies: false,
        http_proxy: None,
        https_proxy: None,
        accept_invalid_certificates: false,
        accept_invalid_hostnames: false,
        max_response_bytes: 1024 * 1024,
    };
    adapter
        .connect(id.clone(), ProtocolConfig::Http(config), tx.clone())
        .await
        .map_err(|e| e.to_string())?;
    let outcome = adapter
        .execute(
            &id,
            ProtocolOperation::HttpRequest {
                method: HttpMethod::Get,
                url: url.into(),
                headers: vec![],
                body: HttpBodyPayload::Bytes(vec![]),
            },
            tx.clone(),
        )
        .await;
    adapter.disconnect(&id, tx).await.unwrap();
    outcome.map_err(|e| e.to_string())?;
    while let Ok(event) = rx.try_recv() {
        if let ProtocolEvent::ResponseReceived {
            status_code, body, ..
        } = event
        {
            assert_eq!(status_code, 200);
            return Ok(String::from_utf8(body).unwrap());
        }
    }
    panic!("missing response")
}
#[tokio::test]
async fn tls_https_rejects_unknown_ca_and_accepts_scoped_private_trust() {
    let (manager, instance, base) = start(server_config("server", false)).await;
    assert!(request(&format!("{base}/health"), None, 2000)
        .await
        .is_err());
    assert!(
        request(&format!("{base}/health"), Some(material(&base, None)), 2000)
            .await
            .unwrap()
            .contains("ready")
    );
    // The private root is per request, not installed globally.
    assert!(request(&format!("{base}/health"), None, 2000)
        .await
        .is_err());
    stop(manager, instance).await;
}

#[tokio::test]
async fn shared_security_graphql_and_sse_use_scoped_mtls() {
    use rustman_network::{GraphqlAdapter, SseAdapter};
    use rustman_protocol_api::{GraphqlConnectionConfig, HttpSecurityConfig, SseConnectionConfig};
    let mut config = server_config("server", true);
    for (path, method, content_type, body) in [
        ("/graphql", HttpRouteMethod::Post, "application/json", r#"{"data":{"__schema":{"types":[]},"hello":"secure"}}"#),
        ("/events", HttpRouteMethod::Get, "text/event-stream", "id: 1\ndata: secure\n\n"),
    ] {
        config.routes.push(HttpRouteConfig { name: path.into(), path: path.into(), method, enabled: true, response: HttpResponseConfig { body: body.into(), headers: vec![HttpHeaderConfig { name: "Content-Type".into(), value: content_type.into(), enabled: true }], ..Default::default() } });
    }
    let (manager, instance, base) = start(config).await;
    let id = SessionId::new("shared-mtls-graphql").unwrap();
    let (tx, mut rx) = mpsc::channel(32);
    let mut graphql = GraphqlAdapter::default();
    let security = HttpSecurityConfig { tls: Some(material(&base, Some("client"))), ..Default::default() };
    graphql.connect(id.clone(), ProtocolConfig::Graphql(GraphqlConnectionConfig { connection_init: None, url: format!("{base}/graphql"), operation_timeout_ms: 2000, headers: vec![], security: security.clone() }), tx.clone()).await.unwrap();
    tokio::time::timeout(Duration::from_secs(3), async {
        while let Some(event) = rx.recv().await {
            match event { ProtocolEvent::SchemaReceived { .. } => return, ProtocolEvent::Error { message, .. } => panic!("{message}"), _ => {} }
        }
        panic!("schema missing")
    }).await.unwrap();
    graphql.disconnect(&id, tx.clone()).await.unwrap();
    let mut sse = SseAdapter::default();
    sse.connect(id.clone(), ProtocolConfig::Sse(SseConnectionConfig { url: format!("{base}/events"), headers: vec![], event_type: String::new(), security }), tx.clone()).await.unwrap();
    tokio::time::timeout(Duration::from_secs(3), async {
        while let Some(event) = rx.recv().await {
            match event { ProtocolEvent::MessageReceived { payload, .. } => { assert_eq!(payload, b"secure"); return; }, ProtocolEvent::Error { message, .. } => panic!("{message}"), _ => {} }
        }
        panic!("event missing")
    }).await.unwrap();
    sse.shutdown(tx).await.unwrap();
    stop(manager, instance).await;
}
#[tokio::test]
async fn tls_mtls_requires_a_client_identity_signed_by_the_configured_ca() {
    let (manager, instance, base) = start(server_config("server", true)).await;
    assert!(
        request(&format!("{base}/health"), Some(material(&base, None)), 2000)
            .await
            .is_err()
    );
    assert!(request(
        &format!("{base}/health"),
        Some(material(&base, Some("wrong-client"))),
        2000
    )
    .await
    .is_err());
    assert!(request(
        &format!("{base}/health"),
        Some(material(&base, Some("client"))),
        2000
    )
    .await
    .unwrap()
    .contains("ready"));
    stop(manager, instance).await;
}
#[tokio::test]
async fn tls_private_ca_does_not_bypass_expiry_or_hostname_verification() {
    for cert in ["expired", "wrong-host"] {
        let (manager, instance, base) = start(server_config(cert, false)).await;
        assert!(
            request(&format!("{base}/health"), Some(material(&base, None)), 2000)
                .await
                .is_err()
        );
        stop(manager, instance).await;
    }
}
#[tokio::test]
async fn tls_scoped_redirects_and_operations_cannot_leave_the_origin() {
    let mut config = server_config("server", false);
    config.routes.push(HttpRouteConfig {
        name: "Downgrade".into(),
        path: "/leave".into(),
        method: HttpRouteMethod::Get,
        enabled: true,
        response: HttpResponseConfig {
            status: 302,
            headers: vec![HttpHeaderConfig {
                name: "Location".into(),
                value: "http://127.0.0.1:9/secret".into(),
                enabled: true,
            }],
            ..Default::default()
        },
    });
    let (manager, instance, base) = start(config).await;
    assert!(request(
        &format!("{base}/leave"),
        Some(material(&base, Some("client"))),
        2000
    )
    .await
    .is_err());
    assert!(request(
        "https://127.0.0.1:9/health",
        Some(material(&base, Some("client"))),
        2000
    )
    .await
    .is_err());
    // Same-origin redirects remain supported.
    assert!(request(
        &format!("{base}/redirect"),
        Some(material(&base, None)),
        2000
    )
    .await
    .is_ok());
    stop(manager, instance).await;
}
#[tokio::test]
async fn tls_timeout_and_shutdown_bound_inflight_and_unfinished_handshakes() {
    let (manager, instance, base) = start(server_config("server", false)).await;
    let error = request(
        &format!("{base}/delay/1000"),
        Some(material(&base, None)),
        100,
    )
    .await
    .unwrap_err();
    assert!(error.contains("timed out"));
    let stalled = tokio::net::TcpStream::connect(instance.bound_address)
        .await
        .unwrap();
    stop(manager, instance).await;
    drop(stalled);
}
#[tokio::test]
async fn tls_service_rejects_invalid_identity_and_never_exposes_loopback_keys_externally() {
    let manager = SimulatorManager::default();
    let mut config = server_config("server", false);
    config.tls.as_mut().unwrap().private_key_file = fixture("client-key.pem");
    let mut profile = SimulatorProfile::loopback(SimulatorKind::Http);
    profile.config = SimulatorConfig::Http(config);
    assert!(manager
        .execute(SimulatorCommand::Start { profile })
        .await
        .is_err());
    let mut profile = SimulatorProfile::loopback(SimulatorKind::Http);
    profile.config = SimulatorConfig::Http(server_config("server", false));
    profile.bind = "0.0.0.0:0".parse().unwrap();
    profile.allow_non_loopback = true;
    assert!(profile.validate().is_err());
}
