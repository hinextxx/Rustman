//! Isolated explicit-trust peer for process and native acceptance, not a product shortcut.
//! Usage: `secure_scenario_fixture <fresh-absolute-directory> [lifetime-seconds: 1..=1800]`.
use opcua::{
    crypto::{CertificateStore, SecurityPolicy, X509Data},
    server::{ServerBuilder, ServerEndpoint, ANONYMOUS_USER_TOKEN_ID},
    types::{ApplicationDescription, ApplicationType, MessageSecurityMode},
};
use std::{path::Path, time::Duration};

fn identity(path: &Path, uri: &str) -> CertificateStore {
    let description = ApplicationDescription {
        application_uri: uri.into(), application_name: "Rustman acceptance".into(),
        application_type: ApplicationType::ClientAndServer, ..Default::default()
    };
    let (store, cert, key) = CertificateStore::new_with_x509_data(path, false, None, None,
        Some(X509Data::from((description, Some(vec!["127.0.0.1".into()])))));
    assert!(cert.is_some() && key.is_some());
    store
}
fn trust(store: &CertificateStore, peer: &CertificateStore) -> std::io::Result<()> {
    let name = CertificateStore::cert_file_name(&peer.read_own_cert().unwrap());
    std::fs::copy(peer.own_certificate_path(), store.trusted_certs_dir().join(name))?;
    Ok(())
}
#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let root = std::path::PathBuf::from(args.next().ok_or("fixture directory required")?);
    let lifetime_seconds = args.next().map(|value| value.parse::<u64>()).transpose()?.unwrap_or(180);
    if args.next().is_some() || !(1..=1800).contains(&lifetime_seconds) {
        return Err("expected a fresh absolute directory and an optional lifetime of 1..=1800 seconds".into());
    }
    if !root.is_absolute() || root.exists() { return Err("a fresh absolute fixture directory is required".into()); }
    std::fs::create_dir_all(&root)?;
    let server_identity = identity(&root.join("server"), "urn:rustman:acceptance:secure-server");
    let trusted = identity(&root.join("trusted"), "urn:rustman:industrial:client");
    let untrusted = identity(&root.join("untrusted"), "urn:rustman:industrial:client");
    trust(&server_identity, &trusted)?;
    trust(&server_identity, &untrusted)?;
    trust(&trusted, &server_identity)?;
    for (name, store) in [("trusted", &trusted), ("untrusted", &untrusted)] {
        std::fs::write(root.join(format!("{name}-certificate")), store.own_certificate_path().to_str().unwrap())?;
        std::fs::write(root.join(format!("{name}-key")), store.own_private_key_path().to_str().unwrap())?;
    }
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    let (server, handle) = ServerBuilder::new()
        .application_name("Rustman secure scenario acceptance")
        .application_uri("urn:rustman:acceptance:secure-server")
        .product_uri("urn:rustman:industrial").pki_dir(root.join("server"))
        .create_sample_keypair(false).trust_client_certs(false)
        .host(address.ip().to_string()).port(address.port())
        .discovery_urls(vec![format!("opc.tcp://{address}/")])
        .add_endpoint("secure", ServerEndpoint::new("/", SecurityPolicy::Basic256Sha256,
            MessageSecurityMode::SignAndEncrypt, &[ANONYMOUS_USER_TOKEN_ID.into()]))
        .build().map_err(std::io::Error::other)?;
    let task = tokio::spawn(server.run_with(listener));
    std::fs::write(root.join("ready"), address.port().to_string())?;
    let _ = tokio::time::timeout(Duration::from_secs(lifetime_seconds), async {
        while !root.join("finish").exists() { tokio::time::sleep(Duration::from_millis(50)).await; }
    }).await;
    handle.cancel();
    task.await??;
    Ok(())
}
