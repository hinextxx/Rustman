//! CoAP use-case admission, independent of the desktop and UDP implementation.
pub mod inspection;
use rustman_protocol_api::{coap::*, ProtocolError};
use std::sync::Arc;
use tokio_util::sync::CancellationToken;
use crate::payloads::{self, PayloadEncoding};

/// Editor conversion is policy only; the transport always receives exact bytes.
pub fn prepare_payload(encoding: PayloadEncoding, input: &str) -> Result<Vec<u8>, String> {
    let bytes = payloads::prepare(encoding, input)?;
    if bytes.len() > MAX_COAP_BODY_BYTES {
        return Err("CoAP payload exceeds 64 KiB".into());
    }
    Ok(bytes)
}

pub fn hydrate_payload(bytes: &[u8], preferred: PayloadEncoding) -> (PayloadEncoding, String) {
    match payloads::file_input(preferred, bytes.to_vec()) {
        Ok(input) => (preferred, input),
        Err(_) => {
            use crate::sockets::{SocketEncoding, SocketEncodingExt};
            (PayloadEncoding::Hex, SocketEncoding::Hex.display(bytes))
        }
    }
}

#[derive(Clone)]
pub struct CoapService(Arc<dyn CoapTransport>);

impl CoapService {
    pub async fn observe(
        &self,
        request: CoapRequest,
        cancellation: CancellationToken,
        notifications: tokio::sync::mpsc::Sender<CoapResponse>,
    ) -> Result<(), ProtocolError> {
        validate_request(&request)?;
        if request.method != CoapMethod::Get {
            return Err(ProtocolError::InvalidConfiguration(
                "Observe requires GET".into(),
            ));
        }
        self.0.observe(request, cancellation, notifications).await
    }
    pub async fn shutdown(&self) {
        self.0.shutdown().await;
    }
    pub fn new(transport: impl CoapTransport + 'static) -> Self {
        Self(Arc::new(transport))
    }

    pub async fn exchange(
        &self,
        request: CoapRequest,
        cancellation: CancellationToken,
    ) -> Result<CoapResponse, ProtocolError> {
        validate_request(&request)?;
        self.0.exchange(request, cancellation).await
    }
}
