//! Session-only credentials and an explicit, origin-bound Redis transport.
use super::RedisError;
use crate::{TlsClientConfig, MAX_TLS_FILE_BYTES};
use std::{fmt, net::SocketAddr};
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

#[derive(Clone)]
pub struct RedisConfig {
    pub endpoint: String,
    pub timeout_ms: u32,
    pub security: Option<RedisSecurity>,
}

#[derive(Clone)]
pub struct RedisSecurity {
    pub tls: TlsClientConfig,
    pub authentication: RedisAuthentication,
    /// Revoked by the credential owner, shared by every outstanding snapshot.
    pub authorization: CancellationToken,
}

#[derive(Clone, Default)]
pub enum RedisAuthentication {
    #[default]
    None,
    UserPassword {
        username: Zeroizing<String>,
        password: Zeroizing<String>,
    },
}

impl fmt::Debug for RedisConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RedisConfig")
            .field("timeout_ms", &self.timeout_ms)
            .field("secure", &self.security.is_some())
            .finish_non_exhaustive()
    }
}

impl fmt::Debug for RedisSecurity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RedisSecurity").finish_non_exhaustive()
    }
}

impl fmt::Debug for RedisAuthentication {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RedisAuthentication")
            .finish_non_exhaustive()
    }
}

impl RedisAuthentication {
    pub fn validate(&self) -> Result<(), RedisError> {
        if let Self::UserPassword { username, password } = self {
            if !(1..=1024).contains(&username.len())
                || username
                    .chars()
                    .any(|c| c.is_whitespace() || c.is_control())
                || !(1..=16_384).contains(&password.len())
                || password.chars().any(char::is_control)
            {
                return Err(RedisError::Invalid(
                    "Redis ACL credentials are empty, malformed or exceed their input limit",
                ));
            }
        }
        Ok(())
    }
}

const INVALID: &str =
    "Redis requires redis://IP:port/db or rediss://IP:port/db (0-15) without inline credentials";

struct Endpoint {
    address: SocketAddr,
    secure: bool,
    db: Option<u8>,
}

impl Endpoint {
    fn parse(value: &str) -> Result<Self, &'static str> {
        // Parse the literal authority and raw path together. URL normalization
        // must never turn userinfo, scoped IPv6 or dot segments into valid input.
        if value.len() > 2048 || value.contains('%') {
            return Err(INVALID);
        }
        let (scheme, rest) = value.split_once("://").ok_or(INVALID)?;
        let secure = match scheme {
            "rediss" => true,
            "redis" => false,
            _ => return Err(INVALID),
        };
        let (authority, path) = rest.split_once('/').unwrap_or((rest, ""));
        let address = authority
            .parse::<SocketAddr>()
            .ok()
            .filter(|addr| addr.port() != 0)
            .ok_or(INVALID)?;
        let db = if path.is_empty() {
            None
        } else {
            if !path.bytes().all(|byte| byte.is_ascii_digit()) {
                return Err(INVALID);
            }
            Some(
                path.parse::<u8>()
                    .ok()
                    .filter(|db| *db <= 15)
                    .ok_or(INVALID)?,
            )
        };
        Ok(Self {
            address,
            secure,
            db,
        })
    }

    fn connection(value: &str, timeout_ms: u32) -> Result<(Self, u8), RedisError> {
        if !(100..=30_000).contains(&timeout_ms) {
            return Err(RedisError::Invalid("Redis timeout must be 100-30000 ms"));
        }
        let endpoint = Self::parse(value).map_err(RedisError::Invalid)?;
        let db = endpoint.db.ok_or(RedisError::Invalid(INVALID))?;
        Ok((endpoint, db))
    }
}

pub fn validate_endpoint(endpoint: &str, timeout_ms: u32) -> Result<(), RedisError> {
    Endpoint::connection(endpoint, timeout_ms).map(|_| ())
}

pub(crate) fn tls_origin(value: &str) -> Result<String, &'static str> {
    let endpoint = Endpoint::parse(value)?;
    if !endpoint.secure {
        return Err("Redis TLS requires a rediss://IP:port origin");
    }
    Ok(format!("rediss://{}", endpoint.address))
}

impl RedisConfig {
    pub fn address(&self) -> Result<SocketAddr, RedisError> {
        self.target().map(|(address, _)| address)
    }

    /// Validate the entire security snapshot before resolving its transport.
    pub fn target(&self) -> Result<(SocketAddr, u8), RedisError> {
        let (endpoint, db) = Endpoint::connection(&self.endpoint, self.timeout_ms)?;
        match (endpoint.secure, &self.security) {
            (false, None) => {}
            (true, Some(security)) => {
                if security.authorization.is_cancelled() {
                    return Err(RedisError::Cancelled);
                }
                security.authentication.validate()?;
                let tls = &security.tls;
                let bounded =
                    |bytes: &[u8]| (1..=MAX_TLS_FILE_BYTES).contains(&(bytes.len() as u64));
                let identity = match (&tls.client_certificate_pem, &tls.client_key_pem) {
                    (Some(cert), Some(key)) => bounded(cert) && bounded(key),
                    (None, None) => true,
                    _ => false,
                };
                if tls.origin != format!("rediss://{}", endpoint.address)
                    || !tls.ca_pem.as_deref().is_some_and(bounded)
                    || !identity
                {
                    return Err(RedisError::Invalid(
                        "Redis TLS requires the exact origin, an explicit CA and a complete optional client identity",
                    ));
                }
            }
            _ => {
                return Err(RedisError::Invalid(
                    "Redis security requires both rediss:// and an explicit TLS profile",
                ))
            }
        }
        Ok((endpoint.address, db))
    }
}
