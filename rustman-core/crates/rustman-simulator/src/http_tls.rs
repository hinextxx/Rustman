//! Mature axum-server/rustls serving with bounded local PEM reads.
use axum_server::tls_rustls::{RustlsAcceptor, RustlsConfig};
use rustls::pki_types::{pem::PemObject, CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use rustman_simulator_api::{HttpServerTlsFiles, SimulatorError};
use std::{sync::Arc, time::Duration};
use tokio::io::AsyncReadExt;
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

fn invalid(message: &str) -> SimulatorError {
    SimulatorError::InvalidConfiguration(message.into())
}
async fn file(path: &str) -> Result<Zeroizing<Vec<u8>>, SimulatorError> {
    const MAX: u64 = 256 * 1024;
    let metadata = tokio::fs::metadata(path)
        .await
        .map_err(|_| invalid("TLS file is unavailable"))?;
    if !metadata.is_file() || metadata.len() == 0 || metadata.len() > MAX {
        return Err(invalid(
            "TLS files must be regular files containing 1 to 262144 bytes",
        ));
    }
    let mut bytes = Zeroizing::new(Vec::new());
    tokio::fs::File::open(path)
        .await
        .map_err(|_| invalid("TLS file is unavailable"))?
        .take(MAX + 1)
        .read_to_end(&mut bytes)
        .await
        .map_err(|_| invalid("Could not read TLS file"))?;
    if bytes.is_empty() || bytes.len() as u64 > MAX {
        return Err(invalid("TLS file size is invalid"));
    }
    Ok(bytes)
}
fn certificates(pem: &[u8]) -> Result<Vec<CertificateDer<'static>>, SimulatorError> {
    let certificates = CertificateDer::pem_slice_iter(pem)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| invalid("Invalid certificate PEM"))?;
    if certificates.is_empty() || certificates.len() > 32 {
        return Err(invalid("PEM must contain 1 to 32 certificates"));
    }
    Ok(certificates)
}
pub(crate) async fn server_config(files: &HttpServerTlsFiles) -> Result<rustls::ServerConfig, SimulatorError> {
    files.validate()?;
    let provider = Arc::new(rustls_graviola::default_provider());
    let certs = certificates(&file(&files.certificate_file).await?)?;
    let key = PrivatePkcs8KeyDer::from_pem_slice(&file(&files.private_key_file).await?)
        .map_err(|_| invalid("Server key must be unencrypted PKCS#8 PEM"))?;
    let builder = rustls::ServerConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()
        .map_err(|_| invalid("TLS versions are unavailable"))?;
    let builder = if let Some(path) = &files.client_ca_file {
        let mut roots = rustls::RootCertStore::empty();
        for cert in certificates(&file(path).await?)? {
            roots
                .add(cert)
                .map_err(|_| invalid("Invalid client CA certificate"))?;
        }
        let verifier =
            rustls::server::WebPkiClientVerifier::builder_with_provider(Arc::new(roots), provider)
                .build()
                .map_err(|_| invalid("Invalid client trust configuration"))?;
        builder.with_client_cert_verifier(verifier)
    } else {
        builder.with_no_client_auth()
    };
    let config = builder
        .with_single_cert(certs, PrivateKeyDer::Pkcs8(key))
        .map_err(|_| invalid("Server certificate and key are invalid or do not match"))?;
    Ok(config)
}
pub(crate) async fn config(files: &HttpServerTlsFiles) -> Result<RustlsConfig, SimulatorError> {
    let mut config = server_config(files).await?;
    config.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    Ok(RustlsConfig::from_config(Arc::new(config)))
}
pub(crate) async fn serve(
    listener: tokio::net::TcpListener,
    router: axum::Router,
    config: RustlsConfig,
    cancellation: CancellationToken,
) -> Result<(), SimulatorError> {
    let handle = axum_server::Handle::new();
    let server = axum_server::from_tcp_rustls(
        listener
            .into_std()
            .map_err(|_| invalid("Could not prepare HTTPS listener"))?,
        config.clone(),
    )
    .map_err(|_| invalid("Could not prepare HTTPS server"))?
    .acceptor(RustlsAcceptor::new(config).handshake_timeout(Duration::from_secs(3)))
    .handle(handle.clone());
    let serving = server.serve(router.into_make_service());
    tokio::pin!(serving);
    tokio::select! {
        result=&mut serving=>result.map_err(|_|SimulatorError::Runtime("HTTPS service stopped unexpectedly".into())),
        ()=cancellation.cancelled()=>{
            handle.graceful_shutdown(Some(Duration::from_secs(1)));
            tokio::time::timeout(Duration::from_secs(3),serving).await
                .map_err(|_|SimulatorError::Runtime("HTTPS shutdown timed out".into()))?
                .map_err(|_|SimulatorError::Runtime("HTTPS shutdown failed".into()))
        }
    }
}
