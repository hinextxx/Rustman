use std::{path::Path, time::Duration};

use opcua::{
    crypto::{CertificateStore, SecurityPolicy, X509Data},
    server::{ServerBuilder, ServerEndpoint, ANONYMOUS_USER_TOKEN_ID},
    types::{ApplicationDescription, ApplicationType, MessageSecurityMode},
};
use rustman_iot_api::{ConnectionOptions, DataValue, Endpoint, OpcUaMonitorGroup, OperationKind};
use rustman_iot_runtime::ProtocolConnector;
use rustman_protocol_opcua::OpcUaConnector;

fn identity(path: &Path, uri: &str) -> CertificateStore {
    let description = ApplicationDescription {
        application_uri: uri.into(),
        application_name: "Rustman acceptance".into(),
        application_type: ApplicationType::ClientAndServer,
        ..Default::default()
    };
    let (store, cert, key) = CertificateStore::new_with_x509_data(
        path,
        false,
        None,
        None,
        Some(X509Data::from((
            description,
            Some(vec!["127.0.0.1".into()]),
        ))),
    );
    assert!(cert.is_some() && key.is_some());
    store
}

fn trust(store: &CertificateStore, peer: &CertificateStore) {
    let name = CertificateStore::cert_file_name(&peer.read_own_cert().unwrap());
    let rejected = store.rejected_certs_dir().join(&name);
    if rejected.exists() {
        std::fs::remove_file(rejected).unwrap();
    }
    std::fs::copy(
        peer.own_certificate_path(),
        store.trusted_certs_dir().join(name),
    )
    .unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn secure_monitoring_rejects_untrusted_peer_then_uses_explicit_trust() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let directory = std::env::temp_dir().join(format!(
        "rustman-secure-opcua-{}-{}",
        std::process::id(),
        address.port()
    ));
    let server_pki = directory.join("server");
    let client_pki = directory.join("client");
    let server_identity = identity(&server_pki, "urn:rustman:acceptance:secure-server");
    let client_identity = identity(&client_pki, "urn:rustman:industrial:client");
    trust(&server_identity, &client_identity);
    let (server, handle) = ServerBuilder::new()
        .application_name("Rustman secure acceptance")
        .application_uri("urn:rustman:acceptance:secure-server")
        .product_uri("urn:rustman:industrial")
        .pki_dir(&server_pki)
        .create_sample_keypair(false)
        .trust_client_certs(false)
        .host(address.ip().to_string())
        .port(address.port())
        .discovery_urls(vec![format!("opc.tcp://{address}/")])
        .add_endpoint(
            "secure",
            ServerEndpoint::new(
                "/",
                SecurityPolicy::Basic256Sha256,
                MessageSecurityMode::SignAndEncrypt,
                &[ANONYMOUS_USER_TOKEN_ID.into()],
            ),
        )
        .build()
        .unwrap();
    let task = tokio::spawn(server.run_with(listener));
    let mut options = ConnectionOptions::new(
        Endpoint::new("127.0.0.1", address.port()),
        Duration::from_secs(5),
    );
    options.endpoint.options.extend([
        ("security_policy".into(), "Basic256Sha256".into()),
        ("security_mode".into(), "SignAndEncrypt".into()),
        ("pki_dir".into(), client_pki.to_str().unwrap().into()),
        (
            "certificate_path".into(),
            client_identity
                .own_certificate_path()
                .to_str()
                .unwrap()
                .into(),
        ),
        (
            "private_key_path".into(),
            client_identity
                .own_private_key_path()
                .to_str()
                .unwrap()
                .into(),
        ),
    ]);
    assert!(matches!(OpcUaConnector.connect(options.clone()).await,
        Err(rustman_iot_runtime::RuntimeError::Connection(_))));
    trust(&client_identity, &server_identity);
    let mut client = OpcUaConnector.connect(options).await.unwrap();
    let config = OpcUaMonitorGroup {
        nodes: vec!["i=2258".into()],
        ..Default::default()
    };
    client
        .execute(config.request(OperationKind::Subscribe))
        .await
        .unwrap();
    let mut request = config.request(OperationKind::Read);
    request
        .options
        .insert("subscription".into(), DataValue::Boolean(true));
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let DataValue::List(rows) = client.execute(request.clone()).await.unwrap().value else {
                panic!("expected samples");
            };
            let DataValue::Object(row) = &rows[0] else {
                panic!("expected row");
            };
            if row.get("good") == Some(&DataValue::Boolean(true))
                && row.contains_key("received_unix_ms")
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .unwrap();
    client.disconnect().await.unwrap();
    handle.cancel();
    task.await.unwrap().unwrap();
}
