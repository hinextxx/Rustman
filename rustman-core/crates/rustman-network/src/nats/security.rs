//! Explicit NATS trust and session credentials through unchanged upstream options.
use std::sync::Arc;

use async_nats::{ConnectErrorKind, ConnectOptions};
use rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer, pem::PemObject};
use rustman_protocol_api::nats::{NatsAuthentication, NatsConfig, NatsError};

pub(super) fn options(config: &NatsConfig) -> Result<ConnectOptions, NatsError> {
    let invalid = || {
        NatsError::Invalid(
            "NATS TLS certificate material is invalid; select bounded PEM CA and matching PKCS#8 identity files",
        )
    };
    let mut roots = rustls::RootCertStore::empty();
    if let Some(security) = &config.security {
        crate::http_tls::validate_tls_material(&security.tls).map_err(|_| invalid())?;
        for certificate in
            crate::http_tls::certificates(security.tls.ca_pem.as_deref().ok_or_else(invalid)?)
                .map_err(|_| invalid())?
        {
            roots.add(certificate).map_err(|_| invalid())?;
        }
    }
    // No implicit OS trust, cross-origin identity or plaintext credential fallback.
    let builder =
        rustls::ClientConfig::builder_with_provider(Arc::new(rustls_graviola::default_provider()))
            .with_safe_default_protocol_versions()
            .map_err(|_| invalid())?
            .with_root_certificates(roots);
    let identity = config.security.as_ref().and_then(|security| {
        security
            .tls
            .client_certificate_pem
            .as_deref()
            .zip(security.tls.client_key_pem.as_deref())
    });
    let tls = match identity {
        Some((certificate, key)) => builder
            .with_client_auth_cert(
                crate::http_tls::certificates(certificate).map_err(|_| invalid())?,
                PrivateKeyDer::Pkcs8(
                    PrivatePkcs8KeyDer::from_pem_slice(key).map_err(|_| invalid())?,
                ),
            )
            .map_err(|_| invalid())?,
        _ => builder.with_no_client_auth(),
    };
    let options = ConnectOptions::new()
        .tls_client_config(tls)
        .require_tls(config.security.is_some());
    Ok(
        match config
            .security
            .as_ref()
            .map(|security| &security.authentication)
        {
            Some(NatsAuthentication::Token(token)) => options.token(token.to_string()),
            Some(NatsAuthentication::UserPassword { username, password }) => {
                options.user_and_password(username.to_string(), password.to_string())
            }
            Some(NatsAuthentication::NKey(seed)) => options.nkey(seed.to_string()),
            _ => options,
        },
    )
}

pub(super) fn connection_error(kind: ConnectErrorKind) -> NatsError {
    match kind {
        ConnectErrorKind::Authentication | ConnectErrorKind::AuthorizationViolation => {
            NatsError::Authentication
        }
        ConnectErrorKind::TimedOut => NatsError::Timeout,
        // Upstream IO covers certificates and sockets; do not invent a more precise cause.
        _ => NatsError::Transport,
    }
}
