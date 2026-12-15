//! Typed custom services; tonic/prost-reflect own framing and protobuf.
use crate::telemetry::Telemetry;
use axum::{Router, body::Body, extract::{Request, State}, response::Response, routing::post};
use futures_util::{Stream, stream};
use prost::Message;
use prost_reflect::{DescriptorPool, DynamicMessage, MessageDescriptor};
use rustman_simulator_api::{GrpcServerConfig, GrpcCustomConfig, GrpcCustomResponse, SimulatorError, TrafficDirection};
use std::{future::Future, pin::Pin, sync::{Arc, atomic::{AtomicU32, Ordering}}, time::Duration};
use tokio_util::sync::CancellationToken;
use tonic::{Status, codec::{Codec, DecodeBuf, Decoder, EncodeBuf, Encoder}, metadata::MetadataMap};

const MAX_MESSAGE: usize = 64 * 1024;
fn invalid(message: &str) -> SimulatorError { SimulatorError::InvalidConfiguration(message.into()) }
#[derive(Clone)]
enum PreparedResponse {
    Unary(DynamicMessage),
    Stream { messages: Arc<Vec<DynamicMessage>>, interval_ms: u64, terminal_status: u32 },
}
fn prepare(config: &GrpcCustomConfig) -> Result<(MessageDescriptor, PreparedResponse, MetadataMap), SimulatorError> {
    config.validate()?;
    let pool = DescriptorPool::decode(config.descriptors.as_slice()).map_err(|_| invalid("Invalid service descriptor set"))?;
    if pool.files().len() > 64 || pool.services().map(|s| s.methods().len()).sum::<usize>() > 512 {
        return Err(invalid("Descriptor set exceeds 64 files / 512 methods"));
    }
    let (service, method) = config.method.strip_prefix('/').and_then(|v| v.split_once('/'))
        .ok_or_else(|| invalid("Select a fully qualified method"))?;
    let method = pool.get_service_by_name(service).and_then(|s| s.methods().find(|m| m.name() == method))
        .ok_or_else(|| invalid("Method is missing from imported descriptors"))?;
    let streaming = matches!(config.response, GrpcCustomResponse::ServerStream { .. });
    if method.is_client_streaming() || method.is_server_streaming() != streaming {
        return Err(invalid("Response mode must match unary or server-streaming descriptors; custom client/bidirectional streams are unsupported"));
    }
    let decode = |json: &str| -> Result<DynamicMessage, SimulatorError> {
        let mut de = serde_json::Deserializer::from_str(json);
        let response = DynamicMessage::deserialize(method.output(), &mut de).map_err(|e|
            invalid(&format!("Response does not match output type at line {}, column {}", e.line(), e.column())))?;
        de.end().map_err(|_| invalid("Unexpected data after response JSON"))?;
        if response.encoded_len() > MAX_MESSAGE { return Err(invalid("Encoded response exceeds 64 KiB")); }
        Ok(response)
    };
    let response = match &config.response {
        GrpcCustomResponse::Unary { json } => PreparedResponse::Unary(decode(json)?),
        GrpcCustomResponse::ServerStream { messages, interval_ms, terminal_status } => {
            let messages = messages.iter().enumerate().map(|(index, json)| decode(json)
                .map_err(|error| invalid(&format!("Stream message {}: {}", index + 1, error.user_message()))))
                .collect::<Result<Vec<_>, _>>()?;
            if messages.iter().map(DynamicMessage::encoded_len).sum::<usize>() > 256 * 1024 {
                return Err(invalid("Encoded stream exceeds 256 KiB"));
            }
            PreparedResponse::Stream { messages: Arc::new(messages), interval_ms: *interval_ms, terminal_status: *terminal_status }
        }
    };
    let mut metadata = MetadataMap::new();
    for (key, value) in &config.metadata {
        metadata.insert(key.parse::<tonic::metadata::MetadataKey<tonic::metadata::Ascii>>().map_err(|_| invalid("Invalid metadata key"))?,
            value.parse().map_err(|_| invalid("Invalid metadata value"))?);
    }
    Ok((method.input(), response, metadata))
}
pub(crate) fn validate(config: &GrpcCustomConfig) -> Result<(), SimulatorError> { prepare(config).map(|_| ()) }

#[derive(Clone)]
struct Custom {
    slots: Arc<tokio::sync::Semaphore>, input: MessageDescriptor, response: PreparedResponse,
    metadata: MetadataMap, config: Arc<GrpcServerConfig>, cancel: CancellationToken, telemetry: Telemetry,
}
impl Custom {
    async fn ready(&self) -> Result<(), Status> {
        self.telemetry.record(TrafficDirection::ClientToServer, "Custom gRPC request decoded");
        tokio::select! {
            biased;
            () = self.cancel.cancelled() => return Err(Status::unavailable("Service stopped")),
            () = tokio::time::sleep(Duration::from_millis(self.config.delay_ms)) => {},
        }
        if self.config.status_code != 0 {
            return Err(Status::with_metadata(tonic::Code::from_i32(self.config.status_code as i32), "Configured pre-response status", self.metadata.clone()));
        }
        Ok(())
    }
}
impl tonic::server::UnaryService<DynamicMessage> for Custom {
    type Response = DynamicMessage;
    type Future = Pin<Box<dyn Future<Output = Result<tonic::Response<DynamicMessage>, Status>> + Send>>;
    fn call(&mut self, _: tonic::Request<DynamicMessage>) -> Self::Future {
        let this = self.clone();
        Box::pin(async move {
            this.ready().await?;
            let PreparedResponse::Unary(message) = this.response else { return Err(Status::internal("Incorrect response mode")); };
            let mut response = tonic::Response::new(message);
            *response.metadata_mut() = this.metadata;
            this.telemetry.record(TrafficDirection::ServerToClient, "Custom unary response prepared; not peer receipt");
            Ok(response)
        })
    }
}
type Messages = Pin<Box<dyn Stream<Item = Result<DynamicMessage, Status>> + Send>>;
struct Streaming {
    state: Custom,
    permit: Option<tokio::sync::OwnedSemaphorePermit>,
}
impl tonic::server::ServerStreamingService<DynamicMessage> for Streaming {
    type Response = DynamicMessage;
    type ResponseStream = Messages;
    type Future = Pin<Box<dyn Future<Output = Result<tonic::Response<Messages>, Status>> + Send>>;
    fn call(&mut self, _: tonic::Request<DynamicMessage>) -> Self::Future {
        let this = self.state.clone();
        let permit = Arc::new(self.permit.take().expect("One admitted stream per service call"));
        Box::pin(async move {
            this.ready().await?;
            let PreparedResponse::Stream { messages, interval_ms, terminal_status } = this.response else { return Err(Status::internal("Incorrect stream mode")); };
            let (tx, rx) = tokio::sync::mpsc::channel(1);
            // The terminal outcome is independent of queue capacity, so Stop
            // cannot turn a full queue into a false successful end-of-stream.
            let terminal = Arc::new(AtomicU32::new(14));
            let outcome = terminal.clone();
            let worker_permit = permit.clone();
            let metadata = this.metadata.clone();
            tokio::spawn(async move {
                let _permit = worker_permit;
                let deadline = tokio::time::sleep(Duration::from_millis(interval_ms * messages.len() as u64 + 5000));
                tokio::pin!(deadline);
                for message in messages.iter() {
                    tokio::select! {
                        biased;
                        () = this.cancel.cancelled() => return,
                        () = tx.closed() => return,
                        () = &mut deadline => { outcome.store(4, Ordering::Release); return; },
                        () = tokio::time::sleep(Duration::from_millis(interval_ms)) => {},
                    }
                    tokio::select! {
                        biased;
                        () = this.cancel.cancelled() => return,
                        () = tx.closed() => return,
                        () = &mut deadline => { outcome.store(4, Ordering::Release); return; },
                        result = tx.send(message.clone()) => { if result.is_err() { return; } },
                    }
                    this.telemetry.record(TrafficDirection::ServerToClient, "Custom stream message prepared; not peer receipt");
                }
                outcome.store(terminal_status, Ordering::Release);
            });
            let events = stream::unfold((rx, terminal, metadata, permit, false), |(mut rx, terminal, metadata, permit, ended)| async move {
                if ended { return None; }
                if let Some(message) = rx.recv().await {
                    return Some((Ok(message), (rx, terminal, metadata, permit, false)));
                }
                let code = terminal.load(Ordering::Acquire);
                if code == 0 { return None; }
                Some((Err(Status::with_metadata(tonic::Code::from_i32(code as i32), "Configured or interrupted stream terminal status", metadata.clone())), (rx, terminal, metadata, permit, true)))
            });
            let mut response = tonic::Response::new(Box::pin(events) as Messages);
            *response.metadata_mut() = this.metadata;
            Ok(response)
        })
    }
}

pub(crate) fn router(config: &GrpcServerConfig, cancel: CancellationToken, telemetry: Telemetry) -> Result<Router, SimulatorError> {
    let custom = config.custom.as_ref().ok_or_else(|| invalid("Missing custom configuration"))?;
    let (input, response, metadata) = prepare(custom)?;
    let state = Custom { slots: Arc::new(tokio::sync::Semaphore::new(32)), input, response, metadata,
        config: Arc::new(config.clone()), cancel, telemetry };
    Ok(Router::new().route(&custom.method, post(handle)).with_state(state))
}
async fn handle(State(state): State<Custom>, request: Request) -> Response {
    let Ok(slot) = state.slots.clone().try_acquire_owned() else {
        return Status::resource_exhausted("Custom service is at its 32-call limit").into_http::<Body>();
    };
    let deadline = Duration::from_millis(state.config.delay_ms + 5000);
    let mut grpc = tonic::server::Grpc::new(DynamicCodec(state.input.clone()))
        .max_decoding_message_size(MAX_MESSAGE).max_encoding_message_size(MAX_MESSAGE);
    let cancel = state.cancel.clone();
    let streaming = matches!(state.response, PreparedResponse::Stream { .. });
    tokio::select! {
        () = cancel.cancelled() => Status::unavailable("Service stopped").into_http::<Body>(),
        response = tokio::time::timeout(deadline, async move {
            if streaming { grpc.server_streaming(Streaming { state, permit: Some(slot) }, request).await }
            else { let _slot = slot; grpc.unary(state, request).await }
        }) => match response {
            Ok(response) => response.map(Body::new),
            Err(_) => Status::deadline_exceeded("Custom service request budget expired").into_http::<Body>(),
        },
    }
}

struct DynamicCodec(MessageDescriptor);
struct DynamicEncoder;
struct DynamicDecoder(MessageDescriptor);
impl Codec for DynamicCodec {
    type Encode = DynamicMessage;
    type Decode = DynamicMessage;
    type Encoder = DynamicEncoder;
    type Decoder = DynamicDecoder;
    fn encoder(&mut self) -> Self::Encoder {
        DynamicEncoder
    }
    fn decoder(&mut self) -> Self::Decoder {
        DynamicDecoder(self.0.clone())
    }
}
impl Encoder for DynamicEncoder {
    type Item = DynamicMessage;
    type Error = Status;
    fn encode(&mut self, value: DynamicMessage, dst: &mut EncodeBuf<'_>) -> Result<(), Status> {
        value
            .encode(dst)
            .map_err(|_| Status::internal("Could not encode configured response"))
    }
}
impl Decoder for DynamicDecoder {
    type Item = DynamicMessage;
    type Error = Status;
    fn decode(&mut self, src: &mut DecodeBuf<'_>) -> Result<Option<DynamicMessage>, Status> {
        DynamicMessage::decode(self.0.clone(), src)
            .map(Some)
            .map_err(|_| {
                Status::invalid_argument("Request does not decode as the configured input type")
            })
    }
}
