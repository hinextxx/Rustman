use super::{invalid, transport};
use prost::Message;
use rustman_protocol_api::{grpc::*, ProtocolError};
use std::collections::{BTreeMap, VecDeque};
use tonic::transport::Channel;
use tonic_reflection::pb::v1::{
    server_reflection_request::MessageRequest, server_reflection_response::MessageResponse,
    ServerReflectionRequest, ServerReflectionResponse,
};

async fn ask(
    channel: Channel,
    config: &GrpcConnection,
    path: &'static str,
    query: MessageRequest,
) -> Result<MessageResponse, tonic::Status> {
    let mut client = tonic::client::Grpc::new(channel)
        .max_decoding_message_size(MAX_GRPC_SCHEMA_BYTES)
        .max_encoding_message_size(8192);
    client
        .ready()
        .await
        .map_err(|_| tonic::Status::unavailable("Reflection transport is unavailable"))?;
    let request = super::request(
        config,
        tokio_stream::iter([ServerReflectionRequest {
            host: String::new(),
            message_request: Some(query),
        }]),
    )
    .map_err(|_| tonic::Status::invalid_argument("Invalid reflection metadata"))?;
    // v1 and v1alpha use the same protobuf wire fields; only their service path differs.
    let response = client
        .streaming(
            request,
            path.parse().unwrap(),
            tonic_prost::ProstCodec::<ServerReflectionRequest, ServerReflectionResponse>::default(),
        )
        .await?;
    response
        .into_inner()
        .message()
        .await?
        .and_then(|v| v.message_response)
        .ok_or_else(|| tonic::Status::data_loss("Empty reflection response"))
}
pub async fn discover(config: &GrpcConnection) -> Result<GrpcSchema, ProtocolError> {
    let channel = super::channel(config).await?;
    let mut path = "/grpc.reflection.v1.ServerReflection/ServerReflectionInfo";
    let first = ask(
        channel.clone(),
        config,
        path,
        MessageRequest::ListServices(String::new()),
    )
    .await;
    let first = match first {
        Err(error) if error.code() == tonic::Code::Unimplemented => {
            path = "/grpc.reflection.v1alpha.ServerReflection/ServerReflectionInfo";
            ask(
                channel.clone(),
                config,
                path,
                MessageRequest::ListServices(String::new()),
            )
            .await
        }
        value => value,
    }
    .map_err(|e| {
        transport(format!(
            "Reflection failed ({}); import .proto files if reflection is unavailable",
            e.code()
        ))
    })?;
    let MessageResponse::ListServicesResponse(services) = first else {
        return Err(invalid("Reflection did not return a service list"));
    };
    if services.service.len() > MAX_GRPC_METHODS {
        return Err(invalid("Reflection service count exceeds limit"));
    }
    let mut pending = services
        .service
        .into_iter()
        .filter(|s| !s.name.starts_with("grpc.reflection."))
        .map(|s| MessageRequest::FileContainingSymbol(s.name))
        .collect::<VecDeque<_>>();
    let mut files = BTreeMap::new();
    let mut bytes = 0;
    let mut requests = 0;
    while let Some(query) = pending.pop_front() {
        requests += 1;
        if requests > MAX_GRPC_METHODS + MAX_GRPC_FILES {
            return Err(invalid("Reflection dependency request limit exceeded"));
        }
        let response = ask(channel.clone(), config, path, query)
            .await
            .map_err(|e| transport(format!("Reflection failed ({})", e.code())))?;
        let MessageResponse::FileDescriptorResponse(response) = response else {
            return Err(invalid("Reflection could not resolve a service definition"));
        };
        for encoded in response.file_descriptor_proto {
            let file = prost_types::FileDescriptorProto::decode(encoded.as_slice())
                .map_err(|_| invalid("Malformed reflection descriptor"))?;
            let name = file
                .name
                .clone()
                .ok_or_else(|| invalid("Unnamed reflection descriptor"))?;
            if let Some(previous) = files.get(&name) {
                if previous != &file { return Err(invalid("Reflection changed a descriptor during discovery")); }
                continue;
            }
            bytes += encoded.len();
            files.insert(name, file);
            if bytes > MAX_GRPC_SCHEMA_BYTES || files.len() > MAX_GRPC_FILES {
                return Err(invalid("Reflection schema exceeds size or file limit"));
            }
        }
        if pending.is_empty() {
            let missing = files
                .values()
                .flat_map(|f| f.dependency.iter())
                .filter(|name| !files.contains_key(*name))
                .cloned()
                .collect::<std::collections::BTreeSet<_>>();
            pending.extend(missing.into_iter().map(MessageRequest::FileByFilename));
        }
    }
    super::schema::inspect(
        &prost_types::FileDescriptorSet {
            file: files.into_values().collect(),
        }
        .encode_to_vec(),
    )
}
