//! Shared bounded TLS material; HTTP policy remains separately scoped.
use rustls::pki_types::{pem::PemObject, CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use rustman_protocol_api::{TlsClientConfig, ProtocolError, MAX_TLS_FILE_BYTES};

fn invalid(message: &str) -> ProtocolError {
    ProtocolError::InvalidConfiguration(message.into())
}

pub fn validate_tls_material(tls: &TlsClientConfig) -> Result<(), ProtocolError> {
    crate::install_tls_provider();
    if rustman_protocol_api::tls_profile_origin(&tls.origin)
        .ok()
        .as_deref()
        != Some(&tls.origin)
    {
        return Err(invalid(
            "TLS profile requires an exact canonical secure transport scope",
        ));
    }
    for bytes in [
        tls.ca_pem.as_deref(),
        tls.client_certificate_pem.as_deref(),
        tls.client_key_pem.as_deref().map(Vec::as_slice),
    ]
    .into_iter()
    .flatten()
    {
        if bytes.is_empty() || bytes.len() as u64 > MAX_TLS_FILE_BYTES {
            return Err(invalid("TLS files must contain 1 to 262144 bytes"));
        }
    }
    if let Some(ca) = &tls.ca_pem {
        let mut roots = rustls::RootCertStore::empty();
        for cert in certificates(ca)? {
            roots
                .add(cert)
                .map_err(|_| invalid("Invalid CA certificate"))?;
        }
    }
    match (&tls.client_certificate_pem, &tls.client_key_pem) {
        (Some(cert), Some(key)) => {
            let key = PrivatePkcs8KeyDer::from_pem_slice(key)
                .map_err(|_| invalid("Client key must be unencrypted PKCS#8 PEM"))?;
            rustls::sign::CertifiedKey::from_der(
                certificates(cert)?,
                PrivateKeyDer::Pkcs8(key),
                &rustls_graviola::default_provider(),
            )
            .map_err(|_| invalid("Client certificate and key are invalid or do not match"))?;
        }
        (None, None) if tls.ca_pem.is_some() => {}
        _ => {
            return Err(invalid(
                "TLS profile requires a CA or a complete client identity",
            ));
        }
    }
    Ok(())
}

#[cfg(any(feature = "http", feature = "graphql", feature = "sse", feature = "websocket"))]
pub fn validate_http_tls(tls: &TlsClientConfig) -> Result<(), ProtocolError> {
    if rustman_protocol_api::https_origin(&tls.origin).is_err() {
        return Err(invalid("HTTP TLS requires an HTTPS profile"));
    }
    validate_tls_material(tls)
}

#[cfg(any(feature = "websocket", feature = "graphql", feature = "mqtt", feature = "socketio", feature = "tcp"))]
pub(crate) fn rustls_client(tls: &TlsClientConfig) -> Result<rustls::ClientConfig, ProtocolError> {
    validate_tls_material(tls)?;
    let mut roots = rustls::RootCertStore::empty();
    roots.add_parsable_certificates(rustls_native_certs::load_native_certs().certs);
    if let Some(ca) = &tls.ca_pem {
        for cert in certificates(ca)? { roots.add(cert).map_err(|_| invalid("Invalid CA certificate"))?; }
    }
    let builder = rustls::ClientConfig::builder().with_root_certificates(roots);
    match (&tls.client_certificate_pem, &tls.client_key_pem) {
        (Some(cert), Some(key)) => builder.with_client_auth_cert(certificates(cert)?, PrivateKeyDer::Pkcs8(
            PrivatePkcs8KeyDer::from_pem_slice(key).map_err(|_| invalid("Invalid client private key"))?
        )).map_err(|_| invalid("Invalid client certificate identity")),
        _ => Ok(builder.with_no_client_auth()),
    }
}

/// Redis and NATS require explicit roots. NATS also uses an empty trust store
/// for plaintext connections to avoid inheriting any native trust.
#[cfg(any(feature = "redis", feature = "nats"))]
pub(crate) fn explicit_client(
    tls: Option<&TlsClientConfig>,
) -> Result<rustls::ClientConfig, ProtocolError> {
    let mut roots = rustls::RootCertStore::empty();
    if let Some(tls) = tls {
        validate_tls_material(tls)?;
        let ca = tls
            .ca_pem
            .as_deref()
            .ok_or_else(|| invalid("An explicit CA is required"))?;
        for cert in certificates(ca)? {
            roots
                .add(cert)
                .map_err(|_| invalid("Invalid CA certificate"))?;
        }
    }
    let builder = rustls::ClientConfig::builder_with_provider(std::sync::Arc::new(
        rustls_graviola::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .map_err(|_| invalid("No supported TLS protocol version"))?
    .with_root_certificates(roots);
    let identity = tls.and_then(|tls| {
        tls.client_certificate_pem
            .as_deref()
            .zip(tls.client_key_pem.as_deref())
    });
    match identity {
        Some((cert, key)) => builder
            .with_client_auth_cert(
                certificates(cert)?,
                PrivateKeyDer::Pkcs8(
                    PrivatePkcs8KeyDer::from_pem_slice(key)
                        .map_err(|_| invalid("Invalid client private key"))?,
                ),
            )
            .map_err(|_| invalid("Invalid client certificate identity")),
        None => Ok(builder.with_no_client_auth()),
    }
}

pub(crate) fn certificates(pem: &[u8]) -> Result<Vec<CertificateDer<'static>>, ProtocolError> {
    let certs = CertificateDer::pem_slice_iter(pem)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| invalid("Invalid PEM certificate bundle"))?;
    if certs.is_empty() || certs.len() > 32 {
        return Err(invalid("PEM bundle must contain 1 to 32 certificates"));
    }
    Ok(certs)
}

#[cfg(any(feature = "http", feature = "graphql", feature = "sse"))]
pub(crate) fn configure(
    mut client: reqwest::ClientBuilder,
    tls: &TlsClientConfig,
) -> Result<reqwest::ClientBuilder, ProtocolError> {
    validate_http_tls(tls)?;
    if let Some(ca) = &tls.ca_pem {
        for cert in certificates(ca)? {
            client = client.add_root_certificate(
                reqwest::Certificate::from_der(cert.as_ref())
                    .map_err(|_| invalid("Invalid CA certificate"))?,
            );
        }
    }
    if let (Some(cert), Some(key)) = (&tls.client_certificate_pem, &tls.client_key_pem) {
        let mut pem = key.clone();
        pem.extend_from_slice(b"\n");
        pem.extend_from_slice(cert);
        client = client.identity(
            reqwest::Identity::from_pem(&pem)
                .map_err(|_| invalid("Invalid PEM client identity"))?,
        );
    }
    Ok(client)
}

#[cfg(feature = "http")]
pub(crate) fn redirect_policy(follow: bool, origin: Option<String>) -> reqwest::redirect::Policy {
    if !follow {
        return reqwest::redirect::Policy::none();
    }
    reqwest::redirect::Policy::custom(move |attempt| {
        if attempt.previous().len() >= 10 {
            return attempt.error("Too many redirects");
        }
        if origin.as_ref().is_some_and(|scope| {
            !rustman_protocol_api::matches_tls_origin(scope, attempt.url().as_str())
        }) {
            return attempt.error("Redirect leaves the selected TLS profile origin");
        }
        attempt.follow()
    })
}
