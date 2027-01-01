//! Single-attempt setup shared by reads, PubSub, SET and PUBLISH.
use futures_util::{future::BoxFuture, FutureExt};
use redis::{
    aio::MultiplexedConnection, AsyncConnectionConfig, ProtocolVersion, RedisConnectionInfo,
};
use rustls::pki_types::ServerName;
use rustman_protocol_api::redis::{RedisAuthentication, RedisConfig, RedisError};
use std::{sync::Arc, time::Duration};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;
use tokio_util::{either::Either, sync::CancellationToken};

pub(super) fn options() -> AsyncConnectionConfig {
    // All operations use Rustman's outer deadline, including protocol setup.
    AsyncConnectionConfig::new()
        .set_response_timeout(None)
        .set_pipeline_buffer_size(1)
        .set_concurrency_limit(1)
}

pub(super) fn authorization(config: &RedisConfig) -> CancellationToken {
    config
        .security
        .as_ref()
        .map(|s| s.authorization.clone())
        .unwrap_or_default()
}

pub(super) fn server_failure(error: redis::RedisError) -> RedisError {
    // The peer may echo credentials in its diagnostic text.
    match error.code() {
        Some("WRONGPASS" | "NOAUTH") => RedisError::Authentication,
        Some("NOPERM") => RedisError::Authorization,
        _ => RedisError::Transport,
    }
}

pub(super) async fn open(
    config: RedisConfig,
    options: AsyncConnectionConfig,
    protocol: ProtocolVersion,
    stop: &CancellationToken,
) -> Result<(MultiplexedConnection, BoxFuture<'static, ()>), RedisError> {
    let timeout = Duration::from_millis(u64::from(config.timeout_ms));
    let authorization = authorization(&config);
    let opening = async {
        let (address, db) = config.target()?;
        let tls = config
            .security
            .as_ref()
            .map(|security| {
                crate::http_tls::explicit_client(Some(&security.tls))
                    .map(|client| TlsConnector::from(Arc::new(client)))
                    .map_err(|_| RedisError::Invalid("Invalid Redis TLS CA or client identity"))
            })
            .transpose()?;
        let socket = TcpStream::connect(address)
            .await
            .map_err(|_| RedisError::Transport)?;
        let stream = if let Some(tls) = tls {
            let server = ServerName::IpAddress(address.ip().into());
            Either::Right(
                tls.connect(server, socket)
                    .await
                    .map_err(|_| RedisError::Tls)?,
            )
        } else {
            Either::Left(socket)
        };
        if authorization.is_cancelled() || stop.is_cancelled() {
            return Err(RedisError::Cancelled);
        }
        let mut settings = RedisConnectionInfo::default()
            .set_db(i64::from(db))
            .set_protocol(protocol);
        if let Some(security) = &config.security {
            // RESP2 setup may retry AUTH without a username. HELLO 3 AUTH keeps
            // the selected ACL identity and never falls back to the default user.
            settings = settings
                .set_protocol(ProtocolVersion::RESP3)
                .set_skip_set_lib_name();
            if let RedisAuthentication::UserPassword { username, password } =
                &security.authentication
            {
                settings = settings
                    .set_username(username.as_str())
                    .set_password(password.as_str());
            }
        }
        let (connection, driver) =
            MultiplexedConnection::new_with_config(&settings, stream, options)
                .await
                .map_err(server_failure)?;
        // Erase the opaque lifetime so the settings can drop immediately.
        Ok((connection, driver.boxed()))
    };
    tokio::select! {
        biased;
        _ = stop.cancelled() => Err(RedisError::Cancelled),
        _ = authorization.cancelled() => Err(RedisError::Cancelled),
        result = tokio::time::timeout(timeout, opening) => result.map_err(|_| RedisError::Timeout)?,
    }
}
