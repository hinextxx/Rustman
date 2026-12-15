//! Dynamic gRPC use cases with independent input admission and cancellation.
use rustman_protocol_api::{grpc::*, ProtocolError};
use std::sync::Arc;

#[derive(Clone)]
pub struct GrpcService(Arc<dyn GrpcTransport>);
impl GrpcService {
    pub async fn shutdown(&self) -> Result<(), ProtocolError> {
        self.0.shutdown().await
    }
    pub fn new(port: impl GrpcTransport + 'static) -> Self {
        Self(Arc::new(port))
    }
    pub async fn discover(&self, connection: GrpcConnection) -> Result<GrpcSchema, ProtocolError> {
        self.0.discover(connection).await
    }
    pub async fn import(&self, files: Vec<ProtoSource>) -> Result<GrpcSchema, ProtocolError> {
        self.0.import(files).await
    }
    pub fn inspect(&self, descriptors: &[u8]) -> Result<GrpcSchema, ProtocolError> {
        self.0.inspect(descriptors)
    }
    pub fn describe(
        &self,
        schema: &GrpcSchema,
        method: &str,
    ) -> Result<GrpcMethodDetails, ProtocolError> {
        self.0.describe(schema, method)
    }
    pub fn template(&self, schema: &GrpcSchema, method: &str) -> Result<String, ProtocolError> {
        self.0.template(schema, method)
    }
    pub fn start(
        &self,
        connection: GrpcConnection,
        schema: GrpcSchema,
        method: String,
        initial: String,
    ) -> Result<(GrpcControl, GrpcCall), ProtocolError> {
        let security = connection.security.clone();
        let mut call = self
            .0
            .start(connection, schema.clone(), method.clone(), initial)?;
        let control = GrpcControl {
            port: self.0.clone(),
            security,
            schema,
            method,
            input: call.input.take(),
            cancellation: call.cancellation.clone(),
            outcome: call.outcome.clone(),
        };
        Ok((control, call))
    }
    pub fn validate_message(&self, schema: &GrpcSchema, method: &str, json: &str) -> Result<(), ProtocolError> {
        self.0.validate_message(schema, method, json)
    }
}
pub struct GrpcControl {
    security: rustman_protocol_api::HttpSecurityConfig,
    port: Arc<dyn GrpcTransport>,
    schema: GrpcSchema,
    method: String,
    input: Option<tokio::sync::mpsc::Sender<String>>,
    cancellation: tokio_util::sync::CancellationToken,
    outcome: tokio::sync::watch::Receiver<Option<GrpcOutcome>>,
}
impl GrpcControl {
    /// Finite automation waits for queue capacity instead of retrying an admitted send.
    pub async fn send_wait(&self, json: String) -> Result<(), ProtocolError> {
        self.security.validate_credentials()?;
        if !self.can_send() { return Err(ProtocolError::RuntimeUnavailable); }
        self.port.validate_message(&self.schema, &self.method, &json)?;
        let input = self.input.as_ref().ok_or(ProtocolError::RuntimeUnavailable)?;
        tokio::select! {
            biased;
            () = self.cancellation.cancelled() => Err(ProtocolError::RuntimeUnavailable),
            () = self.security.credentials_invalidated() => Err(ProtocolError::RuntimeUnavailable),
            result = input.send(json) => result.map_err(|_| ProtocolError::RuntimeUnavailable),
        }
    }
    pub fn can_send(&self) -> bool {
        self.security.validate_credentials().is_ok()
            && self.input.is_some()
            && !self.cancellation.is_cancelled()
            && self.outcome.borrow().is_none()
    }
    pub fn send(&self, json: String) -> Result<(), ProtocolError> {
        self.security.validate_credentials()?;
        if !self.can_send() {
            return Err(ProtocolError::InvalidConfiguration(
                "The request stream is closed".into(),
            ));
        }
        self.port
            .validate_message(&self.schema, &self.method, &json)?;
        self.input
            .as_ref()
            .unwrap()
            .try_send(json)
            .map_err(|e| match e {
                tokio::sync::mpsc::error::TrySendError::Full(_) => ProtocolError::RuntimeBusy,
                _ => ProtocolError::RuntimeUnavailable,
            })
    }
    pub fn finish_sending(&mut self) {
        self.input.take();
    }
    pub fn cancel(&mut self) {
        self.input.take();
        self.cancellation.cancel();
    }
}
impl Drop for GrpcControl {
    fn drop(&mut self) {
        self.cancel();
    }
}

/// Capture environment and request variables without changing saved templates.
pub fn resolve_input(
    draft: &rustman_domain::request::GrpcDefinition,
    context: &crate::environment::TemplateContext,
) -> Result<(GrpcConnection, String), ProtocolError> {
    Ok((
        resolve_connection(draft, context)?,
        context
            .clone()
            .with_limits(crate::environment::TemplateLimits {
                output_bytes: MAX_GRPC_MESSAGE_BYTES,
                ..Default::default()
            })
            .resolve(&draft.message)
            .map_err(|e| ProtocolError::InvalidConfiguration(e.to_string()))?,
    ))
}

/// Reflection depends on connection inputs, not an unfinished message template.
pub fn resolve_connection(
    draft: &rustman_domain::request::GrpcDefinition,
    context: &crate::environment::TemplateContext,
) -> Result<GrpcConnection, ProtocolError> {
    let context = context
        .clone()
        .with_limits(crate::environment::TemplateLimits {
            output_bytes: MAX_GRPC_MESSAGE_BYTES,
            ..Default::default()
        });
    let resolve = |text: &str| {
        context
            .resolve(text)
            .map_err(|e| ProtocolError::InvalidConfiguration(e.to_string()))
    };
    let metadata = draft
        .metadata
        .iter()
        .filter(|row| row.enabled)
        .map(|row| Ok((resolve(&row.key)?, resolve(&row.value)?)))
        .collect::<Result<_, ProtocolError>>()?;
    Ok(GrpcConnection {
        endpoint: resolve(&draft.endpoint)?.trim().to_string(),
        metadata,
        timeout_ms: draft.timeout_ms,
        security: Default::default(),
    })
}
