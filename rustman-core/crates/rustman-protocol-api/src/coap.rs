//! Bounded, transport-independent CoAP exchanges.
use async_trait::async_trait;
use tokio_util::sync::CancellationToken;

use crate::ProtocolError;

pub const MAX_COAP_BODY_BYTES: usize = 64 * 1024;
pub const MAX_COAP_OPTIONS: usize = 32;

pub use rustman_domain::request::{CoapDefinition as CoapRequest, CoapMethod};

pub fn validate_request(request: &CoapRequest) -> Result<url::Url, ProtocolError> {
    let invalid = |message: &str| ProtocolError::InvalidConfiguration(message.into());
    if request.url.len() > 2048 || request.payload.len() > MAX_COAP_BODY_BYTES {
        return Err(invalid("CoAP URL or payload exceeds its size limit"));
    }
    let url = url::Url::parse(&request.url).map_err(|_| invalid("Invalid CoAP URL"))?;
    if url.scheme() != "coap" {
        return Err(invalid("Only coap:// is supported; DTLS is not enabled"));
    }
    if url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
        || url.port() == Some(0)
    {
        return Err(invalid(
            "CoAP requires a host and nonzero port, without credentials or fragment",
        ));
    }
    if !(100..=120_000).contains(&request.timeout_ms) {
        return Err(invalid("CoAP deadline must be between 100 and 120000 ms"));
    }
    Ok(url)
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CoapResponse {
    pub code: String,
    pub payload: Vec<u8>,
    pub options: Vec<(u16, Vec<u8>)>,
    pub elapsed_ms: u64,
}

#[async_trait]
pub trait CoapTransport: Send + Sync {
    async fn shutdown(&self);
    async fn exchange(
        &self,
        request: CoapRequest,
        cancellation: CancellationToken,
    ) -> Result<CoapResponse, ProtocolError>;
    async fn observe(
        &self,
        request: CoapRequest,
        cancellation: CancellationToken,
        notifications: tokio::sync::mpsc::Sender<CoapResponse>,
    ) -> Result<(), ProtocolError>;
}
