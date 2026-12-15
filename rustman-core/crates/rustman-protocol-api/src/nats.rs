//! Experimental NATS ports; no upstream client, broker or live persistence.
use std::{net::IpAddr, sync::Arc};

use async_trait::async_trait;
use tokio::sync::{mpsc, watch};
use tokio_util::sync::CancellationToken;

pub const MAX_NATS_PAYLOAD: usize = 64 * 1024;
pub const MAX_NATS_HEADERS: usize = 32;
pub const MAX_NATS_HEADER_BYTES: usize = 8 * 1024;
pub const MAX_NATS_SUBSCRIPTIONS: usize = 8;
pub const MAX_NATS_MESSAGES: usize = 32;
pub const MAX_NATS_SESSIONS: usize = 16;
pub const MAX_NATS_PULL_MESSAGES: usize = 4;
pub const MAX_NATS_DELIVERIES: usize = 8;

#[derive(Clone)]
pub struct NatsConfig {
    pub endpoint: String,
    pub timeout_ms: u32,
    pub security: Option<NatsSecurity>,
}

/// Resolved, session-only material. Never serialize this transport configuration.
#[derive(Clone)]
pub struct NatsSecurity {
    pub tls: crate::TlsClientConfig,
    pub authentication: NatsAuthentication,
}

#[derive(Clone, Default)]
pub enum NatsAuthentication {
    #[default]
    None,
    Token(zeroize::Zeroizing<String>),
    UserPassword {
        username: zeroize::Zeroizing<String>,
        password: zeroize::Zeroizing<String>,
    },
    NKey(zeroize::Zeroizing<String>),
}

impl std::fmt::Debug for NatsConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NatsConfig").finish_non_exhaustive()
    }
}
impl std::fmt::Debug for NatsSecurity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NatsSecurity").finish_non_exhaustive()
    }
}
impl std::fmt::Debug for NatsAuthentication {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NatsAuthentication").finish_non_exhaustive()
    }
}

impl NatsAuthentication {
    pub fn validate(&self) -> Result<(), NatsError> {
        let valid = |value: &str| {
            !value.is_empty() && value.len() <= 16_384 && !value.chars().any(char::is_control)
        };
        let allowed = match self {
            Self::None => true,
            Self::Token(value) => valid(value),
            Self::UserPassword { username, password } => {
                valid(username) && username.len() <= 1024 && valid(password)
            }
            // Upstream validates the seed checksum and nonce signature; never decode it here.
            Self::NKey(seed) => {
                (1..=128).contains(&seed.len())
                    && seed
                        .bytes()
                        .all(|c| c.is_ascii_uppercase() || (b'2'..=b'7').contains(&c))
            }
        };
        if allowed {
            Ok(())
        } else {
            Err(NatsError::Invalid(
                "NATS credentials are empty, malformed or exceed their input limit",
            ))
        }
    }
}

impl NatsConfig {
    pub fn validate(&self) -> Result<(), NatsError> {
        if self.endpoint.len() > 2048
            || self
                .endpoint
                .chars()
                .any(|c| c.is_whitespace() || c.is_control())
            || !(100..=30_000).contains(&self.timeout_ms)
        {
            return Err(NatsError::Invalid("Endpoint or timeout exceeds its limit"));
        }
        let url = url::Url::parse(&self.endpoint)
            .map_err(|_| NatsError::Invalid("Invalid NATS endpoint"))?;
        let host = url.host_str().unwrap_or("").trim_matches(['[', ']']);
        if !matches!(url.scheme(), "nats" | "tls")
            || host.parse::<IpAddr>().is_err()
            || url.port().is_none_or(|port| port == 0)
            || !url.username().is_empty()
            || url.password().is_some()
            || !matches!(url.path(), "" | "/")
            || url.query().is_some()
            || url.fragment().is_some()
        {
            return Err(NatsError::Invalid(
                "NATS requires nats://IP:port or tls://IP:port without inline credentials; DNS is not enabled",
            ));
        }
        match (url.scheme(), &self.security) {
            ("nats", None) => {}
            ("tls", Some(security)) => {
                if !crate::matches_tls_scope(&security.tls.origin, &self.endpoint)
                    || security.tls.ca_pem.is_none()
                {
                    return Err(NatsError::Invalid(
                        "NATS TLS requires an exact origin and explicit CA trust",
                    ));
                }
                security.authentication.validate()?;
            }
            _ => {
                return Err(NatsError::Invalid(
                    "NATS TLS and credentials require tls:// and an explicit trusted TLS profile; plaintext fallback is forbidden",
                ));
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug)]
pub enum NatsCommand {
    Subscribe {
        id: String,
        subject: String,
        queue_group: Option<String>,
    },
    Unsubscribe {
        subscription: NatsSubscription,
    },
    Publish {
        subject: String,
        reply: Option<String>,
        headers: Vec<(String, String)>,
        payload: Vec<u8>,
    },
    Request {
        subject: String,
        headers: Vec<(String, String)>,
        payload: Vec<u8>,
    },
    JetStreamPublish {
        stream: String,
        subject: String,
        message_id: Option<String>,
        headers: Vec<(String, String)>,
        payload: Vec<u8>,
    },
    JetStreamFetch {
        stream: String,
        consumer: String,
        max_messages: usize,
    },
    JetStreamAck {
        delivery: NatsDeliveryHandle,
    },
}

pub fn validate_subject(subject: &str, subscription: bool) -> Result<(), NatsError> {
    if subject.is_empty()
        || subject.len() > 256
        || subject.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return Err(NatsError::Invalid(
            "Subject requires 1-256 bytes without whitespace or controls",
        ));
    }
    let mut tokens = subject.split('.').peekable();
    while let Some(token) = tokens.next() {
        let wildcard = subscription && (token == "*" || (token == ">" && tokens.peek().is_none()));
        if token.is_empty() || (!wildcard && token.contains(['*', '>'])) {
            return Err(NatsError::Invalid(
                "Invalid subject tokens or wildcard placement",
            ));
        }
    }
    Ok(())
}

pub fn validate_headers(headers: &[(String, String)]) -> Result<(), NatsError> {
    if headers.len() > MAX_NATS_HEADERS {
        return Err(NatsError::Invalid("Header count or size limit exceeded"));
    }
    let bytes = headers
        .iter()
        .map(|(k, v)| k.len().saturating_add(v.len()).saturating_add(4))
        .fold(0usize, usize::saturating_add);
    if bytes > MAX_NATS_HEADER_BYTES {
        return Err(NatsError::Invalid("Header count or size limit exceeded"));
    }
    for (key, value) in headers {
        if key.is_empty()
            || !key.bytes().all(|c| c.is_ascii_graphic() && c != b':')
            || value.chars().any(|c| c.is_control())
        {
            return Err(NatsError::Invalid("Invalid NATS header name or value"));
        }
    }
    Ok(())
}

impl NatsCommand {
    pub fn validate(&self) -> Result<(), NatsError> {
        match self {
            Self::Subscribe {
                id,
                subject,
                queue_group,
            } => {
                validate_id(id)?;
                validate_subject(subject, true)?;
                if let Some(queue) = queue_group {
                    validate_subject(queue, false)?;
                }
                Ok(())
            }
            Self::Unsubscribe { subscription } => {
                if subscription.session_id == 0 || subscription.generation == 0 {
                    return Err(NatsError::Invalid("Subscription generation is required"));
                }
                validate_id(&subscription.id)
            }
            Self::Publish {
                subject,
                reply,
                headers,
                payload,
            } => {
                validate_publish(subject, headers, payload)?;
                if let Some(reply) = reply {
                    validate_subject(reply, false)?;
                }
                Ok(())
            }
            Self::Request {
                subject,
                headers,
                payload,
            } => validate_publish(subject, headers, payload),
            Self::JetStreamPublish {
                stream,
                subject,
                message_id,
                headers,
                payload,
            } => {
                validate_jetstream_name(stream)?;
                validate_publish(subject, headers, payload)?;
                if message_id.as_ref().is_some_and(|id| {
                    id.is_empty() || id.len() > 128 || !id.bytes().all(|b| b.is_ascii_graphic())
                }) {
                    return Err(NatsError::Invalid(
                        "Message ID requires 1-128 visible ASCII bytes",
                    ));
                }
                if headers.iter().any(|(name, _)| {
                    name.eq_ignore_ascii_case("Nats-Expected-Stream")
                        || name.eq_ignore_ascii_case("Nats-Msg-Id")
                }) {
                    return Err(NatsError::Invalid(
                        "Use the explicit stream and message ID fields, not reserved JetStream headers",
                    ));
                }
                let mut framed = headers.clone();
                framed.push(("Nats-Expected-Stream".into(), stream.clone()));
                if let Some(id) = message_id {
                    framed.push(("Nats-Msg-Id".into(), id.clone()));
                }
                validate_headers(&framed)?;
                Ok(())
            }
            Self::JetStreamFetch {
                stream,
                consumer,
                max_messages,
            } => {
                validate_jetstream_name(stream)?;
                validate_jetstream_name(consumer)?;
                if !(1..=MAX_NATS_PULL_MESSAGES).contains(max_messages) {
                    return Err(NatsError::Invalid("JetStream fetch requires 1-4 messages"));
                }
                Ok(())
            }
            Self::JetStreamAck { delivery } => {
                if delivery.session_id == 0 || delivery.delivery_id == 0 {
                    return Err(NatsError::Invalid(
                        "JetStream delivery identity is required",
                    ));
                }
                Ok(())
            }
        }
    }
}

pub fn validate_jetstream_name(name: &str) -> Result<(), NatsError> {
    validate_id(name).map_err(|_| {
        NatsError::Invalid(
            "JetStream names require 1-64 ASCII letters, digits, dashes or underscores",
        )
    })
}

fn validate_id(id: &str) -> Result<(), NatsError> {
    if id.is_empty()
        || id.len() > 64
        || !id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-_".contains(&c))
    {
        return Err(NatsError::Invalid(
            "Subscription ID requires 1-64 ASCII letters, digits, dashes or underscores",
        ));
    }
    Ok(())
}

fn validate_publish(
    subject: &str,
    headers: &[(String, String)],
    payload: &[u8],
) -> Result<(), NatsError> {
    validate_subject(subject, false)?;
    validate_headers(headers)?;
    if payload.len() > MAX_NATS_PAYLOAD {
        return Err(NatsError::Invalid("Payload exceeds 64 KiB"));
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NatsSubscription {
    pub session_id: u64,
    pub id: String,
    pub generation: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NatsMessage {
    pub subscription: Option<NatsSubscription>,
    pub subject: String,
    pub reply: Option<String>,
    pub headers: Vec<(String, String)>,
    pub payload: Vec<u8>,
    pub status: Option<u16>,
    pub description: Option<String>,
}

/// A non-persistable receipt identity, not a broker reply subject or sequence input.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NatsDeliveryHandle {
    pub session_id: u64,
    pub delivery_id: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NatsDelivery {
    pub handle: NatsDeliveryHandle,
    pub message: NatsMessage,
    pub stream: String,
    pub consumer: String,
    pub stream_sequence: u64,
    pub consumer_sequence: u64,
    pub delivery_count: u64,
    pub pending: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NatsPublishAck {
    pub stream: String,
    pub sequence: u64,
    pub duplicate: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NatsOutcome {
    Subscribed(NatsSubscription),
    Unsubscribed,
    /// Flushed to the server, not a durable or subscriber-processing acknowledgement.
    Published,
    Reply(NatsMessage),
    JetStreamPublished(NatsPublishAck),
    JetStreamFetched(Vec<NatsDelivery>),
    JetStreamAcknowledged(NatsDeliveryHandle),
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NatsError {
    #[error("{0}")]
    Invalid(&'static str),
    #[error("NATS operation queue or session capacity is full")]
    Busy,
    #[error("NATS session closed; automatic reconnect and replay are disabled")]
    Closed,
    #[error("NATS operation cancelled; delivery may be unknown and is never replayed")]
    Cancelled,
    #[error("NATS operation timed out; delivery may be unknown and the session is closed")]
    Timeout,
    #[error("No NATS responders are available for this subject")]
    NoResponders,
    #[error("JetStream stream or consumer is unavailable; nothing was provisioned")]
    JetStreamUnavailable,
    #[error("NATS transport failed; delivery may be unknown and is never replayed")]
    Transport,
    #[error("NATS authentication failed; verify the selected session credentials")]
    Authentication,
    #[error("NATS receive consumer is too slow or unavailable; session closed")]
    SlowConsumer,
    #[error("Incoming NATS message exceeds the retained-message limits; session closed")]
    OversizedMessage,
    #[error("NATS runtime cleanup was not acknowledged")]
    CleanupUnconfirmed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NatsState {
    Connecting,
    Connected,
    /// Published only after the exclusively owned runtime has been destroyed.
    Closed(Option<NatsError>),
}

pub struct NatsConnection {
    pub session: Arc<dyn NatsSession>,
    pub messages: mpsc::Receiver<NatsMessage>,
}

#[async_trait]
pub trait NatsSession: Send + Sync {
    fn state(&self) -> watch::Receiver<NatsState>;
    async fn execute(
        &self,
        command: NatsCommand,
        cancellation: CancellationToken,
    ) -> Result<NatsOutcome, NatsError>;
    async fn close(&self) -> Result<(), NatsError>;
}

#[async_trait]
pub trait NatsConnector: Send + Sync {
    async fn connect(
        &self,
        config: NatsConfig,
        cancellation: CancellationToken,
    ) -> Result<NatsConnection, NatsError>;
}
