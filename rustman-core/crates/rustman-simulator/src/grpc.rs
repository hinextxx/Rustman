//! Configurable, bounded gRPC fixtures using generated tonic services and reflection.
use crate::{process::ServerProcess, telemetry::Telemetry};
use futures_util::{stream, Stream, StreamExt};
use rustman_simulator_api::{
    GrpcServerConfig, SimulatorEndpoint, SimulatorError, TrafficDirection,
};
use std::{net::SocketAddr, pin::Pin, sync::Arc, time::Duration};
use tokio_util::sync::CancellationToken;
use tonic::{Request, Response, Status};
mod pb {
    tonic::include_proto!("rustman.inspection");
}
const DESCRIPTORS: &[u8] = tonic::include_file_descriptor_set!("inspection");
#[derive(Clone)]
struct Service {
    config: Arc<GrpcServerConfig>,
    cancel: CancellationToken,
    telemetry: Telemetry,
}
type Messages = Pin<Box<dyn Stream<Item = Result<pb::Message, Status>> + Send>>;
impl Service {
    async fn ready(&self) -> Result<(), Status> {
        tokio::select! { () = self.cancel.cancelled() => return Err(Status::unavailable("Service stopped")), () = tokio::time::sleep(Duration::from_millis(self.config.delay_ms)) => {} }
        if self.config.status_code != 0 {
            let mut metadata = tonic::metadata::MetadataMap::new();
            metadata.insert("x-rustman-error", "configured".parse().unwrap());
            metadata.insert_bin(
                "fixture-bin",
                tonic::metadata::MetadataValue::from_bytes(&[0, 255]),
            );
            return Err(Status::with_metadata(
                tonic::Code::from_i32(self.config.status_code as i32),
                "Configured Rustman fixture error",
                metadata,
            ));
        }
        Ok(())
    }
    fn message(&self, mut message: pb::Message) -> Result<pb::Message, Status> {
        if message.text.len() > 128 * 1024 {
            return Err(Status::resource_exhausted("Fixture text exceeds 128 KiB"));
        }
        message.text.insert_str(0, &self.config.response_prefix);
        self.telemetry.record(
            TrafficDirection::ServerToClient,
            format!("gRPC message: {} bytes", message.text.len()),
        );
        Ok(message)
    }
    fn response<T>(&self, value: T) -> Response<T> {
        let mut response = Response::new(value);
        response
            .metadata_mut()
            .insert("x-rustman-fixture", "grpc".parse().unwrap());
        response
    }
}
#[tonic::async_trait]
impl pb::inspection_server::Inspection for Service {
    async fn echo(&self, request: Request<pb::Message>) -> Result<Response<pb::Message>, Status> {
        self.ready().await?;
        Ok(self.response(self.message(request.into_inner())?))
    }
    type WatchStream = Messages;
    async fn watch(&self, request: Request<pb::Message>) -> Result<Response<Messages>, Status> {
        self.ready().await?;
        let service = self.clone();
        let message = request.into_inner();
        let events = stream::unfold(
            (service, message, 0),
            |(service, mut message, sequence)| async move {
                if sequence >= service.config.stream_count || service.cancel.is_cancelled() {
                    return None;
                }
                tokio::select! { () = service.cancel.cancelled() => return None, () = tokio::time::sleep(Duration::from_millis(service.config.interval_ms)) => {} }
                message.sequence = sequence + 1;
                Some((
                    service.message(message.clone()),
                    (service, message, sequence + 1),
                ))
            },
        );
        Ok(self.response(Box::pin(events)))
    }
    async fn collect(
        &self,
        request: Request<tonic::Streaming<pb::Message>>,
    ) -> Result<Response<pb::Message>, Status> {
        self.ready().await?;
        let mut input = request.into_inner();
        let mut text = String::new();
        let mut count = 0;
        loop {
            let message = tokio::select! { () = self.cancel.cancelled() => return Err(Status::unavailable("Service stopped")), message = input.message() => message? };
            let Some(message) = message else { break };
            if text.len() + message.text.len() > 128 * 1024 || count == 100 {
                return Err(Status::resource_exhausted(
                    "Fixture collection limit exceeded",
                ));
            }
            text.push_str(&message.text);
            count += 1;
        }
        Ok(self.response(self.message(pb::Message {
            text,
            sequence: count,
        })?))
    }
    type ChatStream = Messages;
    async fn chat(
        &self,
        request: Request<tonic::Streaming<pb::Message>>,
    ) -> Result<Response<Messages>, Status> {
        self.ready().await?;
        let service = self.clone();
        let events = request
            .into_inner()
            .take(100)
            .map(move |result| result.and_then(|message| service.message(message)));
        let cancel = self.cancel.clone();
        Ok(self.response(Box::pin(events.take_until(cancel.cancelled_owned()))))
    }
}
pub(crate) async fn spawn(
    bind: SocketAddr,
    config: GrpcServerConfig,
    cancel: CancellationToken,
    telemetry: Telemetry,
) -> Result<ServerProcess, SimulatorError> {
    config.validate()?;
    if let Some(unary) = &config.custom { crate::grpc_custom::validate(unary)?; }
    let listener = tokio::net::TcpListener::bind(bind)
        .await
        .map_err(|e| SimulatorError::Bind(e.to_string()))?;
    let address = listener
        .local_addr()
        .map_err(|e| SimulatorError::Bind(e.to_string()))?;
    let service = Service {
        config: Arc::new(config.clone()),
        cancel: cancel.clone(),
        telemetry: telemetry.clone(),
    };
    let descriptors = config.custom.as_ref().map_or(DESCRIPTORS, |c| c.descriptors.as_slice());
    let reflection = tonic_reflection::server::Builder::configure()
        .register_encoded_file_descriptor_set(descriptors)
        .build_v1()
        .map_err(|e| SimulatorError::Runtime(e.to_string()))?;
    let reflection_alpha = tonic_reflection::server::Builder::configure()
        .register_encoded_file_descriptor_set(descriptors)
        .build_v1alpha()
        .map_err(|e| SimulatorError::Runtime(e.to_string()))?;
    let required = config.required_authorization.clone();
    let router = if config.custom.is_some() {
        crate::grpc_custom::router(&config, cancel.clone(), telemetry)?
            .merge(tonic::service::Routes::new(reflection).add_service(reflection_alpha).into_axum_router())
    } else {
        tonic::service::Routes::new(
            pb::inspection_server::InspectionServer::new(service)
                .max_decoding_message_size(256 * 1024)
                .max_encoding_message_size(256 * 1024),
        ).add_service(reflection).add_service(reflection_alpha).into_axum_router()
    }
    .layer(axum::middleware::from_fn(
        move |request: axum::extract::Request, next: axum::middleware::Next| {
            let required = required.clone();
            async move {
                if !required.is_empty()
                    && request
                        .headers()
                        .get("authorization")
                        .and_then(|v| v.to_str().ok())
                        != Some(required.as_str())
                {
                    return Status::unauthenticated("Fixture authorization is required")
                        .into_http::<axum::body::Body>();
                }
                next.run(request).await
            }
        },
    ));
    let tls = match &config.tls {
        Some(files) => Some(crate::http_tls::config(files).await?),
        None => None,
    };
    let scheme = if tls.is_some() { "https" } else { "http" };
    let task_cancel = cancel.clone();
    let task = tokio::spawn(async move {
        match tls {
            Some(tls) => crate::http_tls::serve(listener, router, tls, task_cancel).await,
            None => axum::serve(listener, router)
                .with_graceful_shutdown(task_cancel.cancelled_owned())
                .await
                .map_err(|e| SimulatorError::Runtime(e.to_string())),
        }
    });
    Ok(ServerProcess::task(
        address,
        vec![SimulatorEndpoint {
            name: "gRPC endpoint".into(),
            uri: format!("{scheme}://{address}"),
        }],
        task,
        cancel,
    ))
}
