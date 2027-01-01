//! Explicit NATS trust and session credentials through unchanged upstream options.
use async_nats::{ConnectErrorKind, ConnectOptions};
use rustman_protocol_api::nats::{NatsAuthentication, NatsConfig, NatsError};

pub(super) fn options(config: &NatsConfig) -> Result<ConnectOptions, NatsError> {
    let profile = config.security.as_ref().map(|security| &security.tls);
    let tls = crate::http_tls::explicit_client(profile).map_err(|_| {
        NatsError::Invalid(
            "NATS TLS certificate material is invalid; select bounded PEM CA and matching PKCS#8 identity files",
        )
    })?;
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
