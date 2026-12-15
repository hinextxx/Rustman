//! Dynamic gRPC over tonic. Scheduling and protobuf stay outside the GUI/application.
mod codec;
mod reflection;
mod schema;
mod authoring;

use async_trait::async_trait;
use base64::{engine::general_purpose::STANDARD, Engine};
use rustman_protocol_api::{grpc::*, ProtocolError};
use std::{sync::Arc, time::Duration};
use tokio::sync::{mpsc, watch, Semaphore};
use tokio_stream::wrappers::ReceiverStream;
use tokio_util::sync::CancellationToken;
use tonic::{
    metadata::{KeyAndValueRef, MetadataMap},
    transport::{Certificate, Channel, ClientTlsConfig, Endpoint, Identity},
    Status,
};

pub(crate) fn invalid(message: &str) -> ProtocolError {
    ProtocolError::InvalidConfiguration(message.into())
}
fn transport(error: impl std::fmt::Display) -> ProtocolError {
    ProtocolError::Transport(error.to_string())
}
#[derive(Clone)]
pub struct GrpcClient {
    runtime: tokio::runtime::Handle,
    calls: Arc<Semaphore>,
    shutdown: CancellationToken,
}
impl GrpcClient {
    pub fn new(runtime: tokio::runtime::Handle) -> Self {
        Self {
            runtime,
            calls: Arc::new(Semaphore::new(8)),
            shutdown: CancellationToken::new(),
        }
    }
}
fn validate(config: &GrpcConnection) -> Result<(), ProtocolError> {
    config.security.validate_credentials()?;
    if config.security.http_proxy.is_some() || config.security.https_proxy.is_some() {
        return Err(invalid(
            "gRPC proxies are not supported; select direct transport",
        ));
    }
    let url = url::Url::parse(&config.endpoint)
        .map_err(|_| invalid("gRPC endpoint must be an HTTP or HTTPS origin"))?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host_str().is_none()
        || url.path() != "/"
        || url.query().is_some()
        || url.fragment().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(invalid(
            "gRPC endpoint requires an HTTP(S) origin without credentials, query or path",
        ));
    }
    if !(100..=300_000).contains(&config.timeout_ms) {
        return Err(invalid("gRPC deadline must be 100 to 300000 ms"));
    }
    if let Some(tls) = &config.security.tls {
        if !rustman_protocol_api::matches_tls_origin(&tls.origin, &config.endpoint) {
            return Err(invalid(
                "gRPC endpoint does not match the TLS profile origin",
            ));
        }
        crate::http_tls::validate_tls_material(tls)?;
    }
    metadata(&config.metadata)?;
    Ok(())
}
fn metadata(rows: &[(String, String)]) -> Result<MetadataMap, ProtocolError> {
    if rows.len() > 64 || rows.iter().map(|(k, v)| k.len() + v.len()).sum::<usize>() > 8192 {
        return Err(invalid("gRPC metadata exceeds 64 entries or 8192 bytes"));
    }
    let mut output = MetadataMap::new();
    for (key, value) in rows {
        if key.starts_with("grpc-")
            || matches!(
                key.as_str(),
                "content-type" | "te" | "host" | "connection" | "transfer-encoding" | "user-agent"
            )
            || key.bytes().any(|c| c.is_ascii_uppercase())
        {
            return Err(invalid(
                "Metadata names must be lowercase and not reserved transport headers",
            ));
        }
        if key.ends_with("-bin") {
            let key =
                tonic::metadata::MetadataKey::<tonic::metadata::Binary>::from_bytes(key.as_bytes())
                    .map_err(|_| invalid("Invalid binary metadata name"))?;
            let bytes = STANDARD
                .decode(value)
                .map_err(|_| invalid("Binary metadata values require base64"))?;
            output.append_bin(key, tonic::metadata::MetadataValue::from_bytes(&bytes));
        } else {
            let key =
                tonic::metadata::MetadataKey::<tonic::metadata::Ascii>::from_bytes(key.as_bytes())
                    .map_err(|_| invalid("Invalid metadata name"))?;
            let mut value = value
                .parse::<tonic::metadata::MetadataValue<_>>()
                .map_err(|_| invalid("Invalid metadata value"))?;
            value.set_sensitive(true);
            output.append(key, value);
        }
    }
    Ok(output)
}
fn pairs(map: &MetadataMap) -> Vec<(String, String)> {
    let mut size = 0;
    map.iter()
        .take(64)
        .filter_map(|entry| {
            let pair = match entry {
                KeyAndValueRef::Ascii(k, v) => (
                    k.to_string(),
                    String::from_utf8_lossy(v.as_encoded_bytes()).into_owned(),
                ),
                KeyAndValueRef::Binary(k, v) => (
                    k.to_string(),
                    v.to_bytes().map(|b| STANDARD.encode(b)).unwrap_or_default(),
                ),
            };
            size += pair.0.len() + pair.1.len();
            (size <= 8192).then_some(pair)
        })
        .collect()
}
async fn channel(config: &GrpcConnection) -> Result<Channel, ProtocolError> {
    validate(config)?;
    crate::install_tls_provider();
    let mut endpoint = Endpoint::from_shared(config.endpoint.clone())
        .map_err(transport)?
        .connect_timeout(Duration::from_millis(config.timeout_ms))
        .buffer_size(8)
        .concurrency_limit(1);
    if config.endpoint.starts_with("https://") {
        let mut tls = ClientTlsConfig::new()
            .with_native_roots()
            .timeout(Duration::from_millis(config.timeout_ms));
        if let Some(profile) = &config.security.tls {
            if let Some(ca) = &profile.ca_pem {
                tls = tls.ca_certificate(Certificate::from_pem(ca));
            }
            if let (Some(cert), Some(key)) =
                (&profile.client_certificate_pem, &profile.client_key_pem)
            {
                tls = tls.identity(Identity::from_pem(cert, key.as_slice()));
            }
        }
        endpoint = endpoint.tls_config(tls).map_err(transport)?;
    }
    endpoint.connect().await.map_err(|_| {
        transport("gRPC connection failed; check endpoint, TLS trust and client identity")
    })
}
fn request<T>(config: &GrpcConnection, body: T) -> Result<tonic::Request<T>, ProtocolError> {
    config.security.validate_credentials()?;
    let mut request = tonic::Request::new(body);
    *request.metadata_mut() = metadata(&config.metadata)?;
    request.set_timeout(Duration::from_millis(config.timeout_ms));
    Ok(request)
}
#[async_trait]
impl GrpcTransport for GrpcClient {
    async fn shutdown(&self) -> Result<(), ProtocolError> {
        self.shutdown.cancel();
        if self.calls.is_closed() { return Ok(()); }
        let permits = self.calls.clone().acquire_many_owned(8).await
            .map_err(|_| ProtocolError::RuntimeUnavailable)?;
        self.calls.close();
        drop(permits);
        Ok(())
    }
    async fn import(&self, files: Vec<ProtoSource>) -> Result<GrpcSchema, ProtocolError> {
        let permit = self
            .calls
            .clone()
            .try_acquire_owned()
            .map_err(|_| ProtocolError::RuntimeBusy)?;
        if self.shutdown.is_cancelled() { return Err(ProtocolError::RuntimeUnavailable); }
        self.runtime
            .spawn_blocking(move || {
                let _permit = permit;
                schema::compile(files)
            })
            .await
            .map_err(|_| transport("Proto import worker failed"))?
    }
    async fn discover(&self, config: GrpcConnection) -> Result<GrpcSchema, ProtocolError> {
        validate(&config)?;
        let permit = self
            .calls
            .clone()
            .try_acquire_owned()
            .map_err(|_| ProtocolError::RuntimeBusy)?;
        if self.shutdown.is_cancelled() { return Err(ProtocolError::RuntimeUnavailable); }
        let shutdown = self.shutdown.clone();
        let task = self.runtime.spawn(async move {
            let _permit = permit;
            tokio::select! {
                biased;
                () = shutdown.cancelled() => Err(ProtocolError::RuntimeUnavailable),
                () = config.security.credentials_invalidated() => Err(invalid("Session credentials expired, changed or cleared; authorize and retry discovery")),
                result = tokio::time::timeout(Duration::from_millis(config.timeout_ms), reflection::discover(&config)) => result.map_err(|_| transport("gRPC discovery deadline exceeded"))?,
            }
        });
        // Dropping a GUI discovery future must cancel its network work.
        let guard = AbortOnDrop(task.abort_handle());
        let result = task
            .await
            .map_err(|_| transport("gRPC discovery stopped"))?;
        drop(guard);
        result
    }
    fn inspect(&self, descriptors: &[u8]) -> Result<GrpcSchema, ProtocolError> {
        schema::inspect(descriptors)
    }
    fn describe(&self, schema: &GrpcSchema, path: &str) -> Result<GrpcMethodDetails, ProtocolError> {
        authoring::describe(schema, path)
    }
    fn template(&self, schema: &GrpcSchema, path: &str) -> Result<String, ProtocolError> {
        authoring::template(schema, path)
    }
    fn validate_message(
        &self,
        schema: &GrpcSchema,
        path: &str,
        json: &str,
    ) -> Result<(), ProtocolError> {
        schema::message(schema::method(schema, path)?.input(), json).map(|_| ())
    }
    fn start(
        &self,
        config: GrpcConnection,
        schema: GrpcSchema,
        path: String,
        initial: String,
    ) -> Result<GrpcCall, ProtocolError> {
        validate(&config)?;
        let method = schema::method(&schema, &path)?;
        schema::message(method.input(), &initial)?;
        let permit = self
            .calls
            .clone()
            .try_acquire_owned()
            .map_err(|_| ProtocolError::RuntimeBusy)?;
        if self.shutdown.is_cancelled() { return Err(ProtocolError::RuntimeUnavailable); }
        let (input_tx, input_rx) = mpsc::channel(GRPC_QUEUE_CAPACITY);
        input_tx
            .try_send(initial)
            .map_err(|_| ProtocolError::RuntimeBusy)?;
        if self.shutdown.is_cancelled() { return Err(ProtocolError::RuntimeUnavailable); }
        let input = method.is_client_streaming().then_some(input_tx);
        let (events_tx, events) = mpsc::channel(GRPC_QUEUE_CAPACITY);
        let (status_tx, outcome) = watch::channel(None);
        let cancellation = CancellationToken::new();
        let cancel = cancellation.clone();
        let security = config.security.clone();
        let shutdown = self.shutdown.clone();
        self.runtime.spawn(async move {
            let _permit = permit;
            let result = tokio::select! {
                biased;
                () = security.credentials_invalidated() => Err(Status::unauthenticated("Session credentials expired, changed or cleared; authorize and reconnect")),
                () = shutdown.cancelled() => Err(Status::cancelled("Workspace is closing")),
                () = cancel.cancelled() => Err(Status::cancelled("Call canceled")),
                () = tokio::time::sleep(Duration::from_millis(config.timeout_ms)) => Err(Status::deadline_exceeded("Call deadline exceeded")),
                result = execute(config,method,path,input_rx,events_tx) => result,
            };
            let outcome = match result {
                Ok(trailers) => GrpcOutcome { code: 0, message: "OK".into(), trailers },
                Err(error) => GrpcOutcome { code: error.code() as i32, message: error.message().chars().take(2048).collect(), trailers: pairs(error.metadata()) },
            };
            status_tx.send_replace(Some(outcome));
        });
        Ok(GrpcCall {
            input,
            events,
            outcome,
            cancellation,
        })
    }
}
struct AbortOnDrop(tokio::task::AbortHandle);
impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}
async fn execute(
    config: GrpcConnection,
    method: prost_reflect::MethodDescriptor,
    path: String,
    input: mpsc::Receiver<String>,
    events: mpsc::Sender<GrpcEvent>,
) -> Result<Vec<(String, String)>, Status> {
    let channel = channel(&config)
        .await
        .map_err(|e| Status::unavailable(e.user_message()))?;
    let mut client = tonic::client::Grpc::new(channel)
        .max_decoding_message_size(MAX_GRPC_MESSAGE_BYTES)
        .max_encoding_message_size(MAX_GRPC_MESSAGE_BYTES);
    client
        .ready()
        .await
        .map_err(|_| Status::unavailable("gRPC transport is not ready"))?;
    let request = request(&config, ReceiverStream::new(input))
        .map_err(|e| Status::invalid_argument(e.user_message()))?;
    let response = client
        .streaming(
            request,
            path.parse()
                .map_err(|_| Status::invalid_argument("Invalid method path"))?,
            codec::JsonCodec {
                input: method.input(),
                output: method.output(),
            },
        )
        .await?;
    events
        .send(GrpcEvent::Headers(pairs(response.metadata())))
        .await
        .map_err(|_| Status::cancelled("Response consumer closed"))?;
    let mut body = response.into_inner();
    let mut count = 0;
    while let Some(message) = body.message().await? {
        count += 1;
        if !method.is_server_streaming() && count > 1 {
            return Err(Status::internal(
                "Unary response contained multiple messages",
            ));
        }
        events
            .send(GrpcEvent::Message(message))
            .await
            .map_err(|_| Status::cancelled("Response consumer closed"))?;
    }
    if !method.is_server_streaming() && count != 1 {
        return Err(Status::internal("Unary response did not contain a message"));
    }
    Ok(body
        .trailers()
        .await?
        .as_ref()
        .map(pairs)
        .unwrap_or_default())
}
