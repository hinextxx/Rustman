use super::invalid;
use prost::Message;
use prost_reflect::{DescriptorPool, DynamicMessage, MethodDescriptor};
use rustman_protocol_api::{grpc::*, ProtocolError};
use std::collections::BTreeMap;

fn validated_pool(bytes: &[u8]) -> Result<DescriptorPool, ProtocolError> {
    if bytes.is_empty() || bytes.len() > MAX_GRPC_SCHEMA_BYTES {
        return Err(invalid("Descriptor set must contain 1 to 262144 bytes"));
    }
    let pool =
        DescriptorPool::decode(bytes).map_err(|_| invalid("Invalid protobuf descriptor set"))?;
    if pool.files().len() > MAX_GRPC_FILES {
        return Err(invalid("Descriptor set exceeds 64 files"));
    }
    if pool
        .services()
        .map(|service| service.methods().len())
        .sum::<usize>()
        > MAX_GRPC_METHODS
    {
        return Err(invalid("Descriptor set exceeds 512 methods"));
    }
    Ok(pool)
}

pub fn inspect(bytes: &[u8]) -> Result<GrpcSchema, ProtocolError> {
    let pool = validated_pool(bytes)?;
    let mut methods = pool
        .services()
        .flat_map(|service| {
            service
                .methods()
                .map(|method| GrpcMethod {
                    path: format!("/{}/{}", service.full_name(), method.name()),
                    client_streaming: method.is_client_streaming(),
                    server_streaming: method.is_server_streaming(),
                })
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    methods.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(GrpcSchema {
        descriptors: bytes.to_vec(),
        methods,
    })
}
pub fn method(schema: &GrpcSchema, path: &str) -> Result<MethodDescriptor, ProtocolError> {
    // Validate and decode once; method lookup does not need a sorted GUI projection.
    let pool = validated_pool(&schema.descriptors)?;
    let (service, method) = path
        .strip_prefix('/')
        .and_then(|v| v.split_once('/'))
        .ok_or_else(|| invalid("Select a gRPC method"))?;
    pool.get_service_by_name(service)
        .and_then(|s| s.methods().find(|m| m.name() == method))
        .ok_or_else(|| invalid("Method is absent from the loaded schema"))
}
pub fn message(
    desc: prost_reflect::MessageDescriptor,
    json: &str,
) -> Result<DynamicMessage, ProtocolError> {
    if json.len() > MAX_GRPC_MESSAGE_BYTES {
        return Err(invalid("gRPC JSON input exceeds 262144 bytes"));
    }
    let mut de = serde_json::Deserializer::from_str(json);
    let name = desc.full_name().to_string();
    let msg = DynamicMessage::deserialize(desc, &mut de).map_err(|error| {
        invalid(&format!("Invalid JSON for {name} at line {}, column {}. Check field names, types and oneof choices in Schema.", error.line(), error.column()))
    })?;
    de.end()
        .map_err(|_| invalid("Unexpected data after JSON message"))?;
    if msg.encoded_len() > MAX_GRPC_MESSAGE_BYTES {
        return Err(invalid("Encoded protobuf message is too large"));
    }
    Ok(msg)
}
struct MemoryFiles(BTreeMap<String, String>);
impl protox::file::FileResolver for MemoryFiles {
    fn open_file(&self, name: &str) -> Result<protox::file::File, protox::Error> {
        if let Some(content) = self.0.get(name) {
            protox::file::File::from_source(name, content)
        } else {
            protox::file::GoogleFileResolver::new().open_file(name)
        }
    }
}
pub fn compile(files: Vec<ProtoSource>) -> Result<GrpcSchema, ProtocolError> {
    if files.is_empty() || files.len() > MAX_GRPC_FILES {
        return Err(invalid("Import requires 1 to 64 proto files"));
    }
    if files.iter().map(|f| f.content.len()).sum::<usize>() > MAX_GRPC_SCHEMA_BYTES {
        return Err(invalid("Combined proto input exceeds 262144 bytes"));
    }
    let mut sources = BTreeMap::new();
    for file in files {
        if file.name.is_empty()
            || file.name.len() > 1024
            || file.name.starts_with('/')
            || file.name.split('/').any(|p| p == ".." || p.is_empty())
            || !file.name.ends_with(".proto")
        {
            return Err(invalid(
                "Proto names must be relative .proto paths without traversal",
            ));
        }
        if sources.insert(file.name, file.content).is_some() {
            return Err(invalid("Duplicate proto file name"));
        }
    }
    let names = sources.keys().cloned().collect::<Vec<_>>();
    let mut compiler = protox::Compiler::with_file_resolver(MemoryFiles(sources));
    compiler.include_imports(true).include_source_info(false);
    compiler
        .open_files(names)
        .map_err(|e| invalid(&format!("Proto import failed: {e}")))?;
    inspect(&compiler.encode_file_descriptor_set())
}
