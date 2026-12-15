//! Saved socket editor configuration and byte-preserving presentation policy.
use crate::environment::{TemplateContext, TemplateLimits};
use rustman_domain::request::InputRow;
use rustman_protocol_api::*;

pub use rustman_domain::request::{SocketDraft, SocketEncoding};

fn socket_context(context: &TemplateContext, variables: &[InputRow]) -> TemplateContext {
    context
        .clone()
        .with_precedence(
            variables
                .iter()
                .filter(|row| row.enabled)
                .map(|row| (row.key.as_str(), row.value.as_str())),
        )
        .with_limits(TemplateLimits {
            output_bytes: MAX_TCP_SEND_BYTES * 4,
            ..Default::default()
        })
}

fn resolve(context: &TemplateContext, value: &str) -> Result<String, ProtocolError> {
    context
        .resolve(value)
        .map_err(|error| ProtocolError::InvalidConfiguration(error.to_string()))
}

/// Resolve only connection fields; a UDP listener needs neither a destination nor a payload.
pub fn prepare_socket_connection(
    draft: &SocketDraft,
    udp: bool,
    context: &TemplateContext,
    variables: &[InputRow],
) -> Result<ProtocolConfig, ProtocolError> {
    let context = socket_context(context, variables);
    let mut resolved = draft.clone();
    resolved.timeout_ms = resolve(&context, &draft.timeout_ms)?;
    if udp {
        resolved.bind = resolve(&context, &draft.bind)?;
    } else {
        resolved.address = resolve(&context, &draft.address)?;
    }
    resolved.connection(udp)
}

/// A send captures its own variables without changing the existing TCP connection target.
pub fn prepare_socket_operation(
    draft: &SocketDraft,
    udp: bool,
    context: &TemplateContext,
    variables: &[InputRow],
) -> Result<ProtocolOperation, ProtocolError> {
    let context = socket_context(context, variables);
    let mut resolved = draft.clone();
    resolved.payload = resolve(&context, &draft.payload)?;
    if udp {
        resolved.address = resolve(&context, &draft.address)?;
    }
    resolved.operation(udp)
}

pub trait SocketEncodingExt {
    fn decode(self, text: &str) -> Result<Vec<u8>, ProtocolError>;
    fn display(self, bytes: &[u8]) -> String;
}

impl SocketEncodingExt for SocketEncoding {
    fn decode(self, text: &str) -> Result<Vec<u8>, ProtocolError> {
        match self {
            Self::Text => Ok(text.as_bytes().to_vec()),
            Self::Hex => hex::decode(
                text.chars()
                    .filter(|c| !c.is_ascii_whitespace())
                    .collect::<String>(),
            )
            .map_err(|_| {
                ProtocolError::InvalidConfiguration(
                    "Hex payload requires complete byte pairs, for example: 00 ff 41".into(),
                )
            }),
        }
    }

    fn display(self, bytes: &[u8]) -> String {
        match self {
            Self::Text => String::from_utf8_lossy(bytes).into_owned(),
            Self::Hex => hex::encode(bytes),
        }
    }
}

pub trait SocketDraftExt {
    fn connection(&self, udp: bool) -> Result<ProtocolConfig, ProtocolError>;
    fn operation(&self, udp: bool) -> Result<ProtocolOperation, ProtocolError>;
}

impl SocketDraftExt for SocketDraft {
    fn connection(&self, udp: bool) -> Result<ProtocolConfig, ProtocolError> {
        let timeout_ms = self.timeout_ms.trim().parse().map_err(|_| {
            ProtocolError::InvalidConfiguration(
                "Timeout must be a whole number of milliseconds".into(),
            )
        })?;
        validate_socket_timeout(timeout_ms)?;
        if self.tls_profile.is_some() {
            return Err(ProtocolError::InvalidConfiguration("Selected TCP TLS profile requires asynchronous security preparation; it cannot be ignored".into()));
        }
        if udp {
            let bind = self.bind.trim().parse().map_err(|_| {
                ProtocolError::InvalidConfiguration(
                    "Local bind requires an IP address and port, for example 127.0.0.1:0".into(),
                )
            })?;
            Ok(ProtocolConfig::Udp(UdpConnectionConfig {
                bind,
                timeout_ms,
            }))
        } else {
            let endpoint = self.address.trim();
            if endpoint.starts_with("tcps:") {
                let origin = tcp_tls_origin(endpoint).map_err(|e| ProtocolError::InvalidConfiguration(e.into()))?;
                return Ok(ProtocolConfig::TcpTls { socket: TcpConnectionConfig {
                    address: origin.trim_start_matches("tcps://").into(), timeout_ms,
                }, tls: None });
            }
            let address = endpoint.to_string();
            validate_socket_address(&address)?;
            Ok(ProtocolConfig::Tcp(TcpConnectionConfig {
                address,
                timeout_ms,
            }))
        }
    }

    fn operation(&self, udp: bool) -> Result<ProtocolOperation, ProtocolError> {
        let limit = if udp {
            MAX_UDP_DATAGRAM_BYTES
        } else {
            MAX_TCP_SEND_BYTES
        };
        if self.payload.len() > limit * 4 {
            return Err(ProtocolError::InvalidConfiguration(format!(
                "Payload input exceeds the {limit}-byte send limit"
            )));
        }
        let payload = self.encoding.decode(&self.payload)?;
        if payload.len() > limit {
            return Err(ProtocolError::InvalidConfiguration(format!(
                "Payload exceeds the {limit}-byte limit"
            )));
        }
        if udp {
            let destination = self.address.trim().to_string();
            validate_socket_address(&destination)?;
            Ok(ProtocolOperation::UdpSend {
                destination,
                payload,
            })
        } else {
            Ok(ProtocolOperation::TcpSend { payload })
        }
    }
}
