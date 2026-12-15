//! Literal service response authoring, separate from protocol decoding and execution.
use crate::{
    protocol::grpc::GrpcSchema,
    simulator::{GrpcCustomConfig, GrpcCustomResponse},
};

pub const STATUS_CHOICES: [&str; 17] = [
    "0 - OK",
    "1 - Cancelled",
    "2 - Unknown",
    "3 - Invalid argument",
    "4 - Deadline exceeded",
    "5 - Not found",
    "6 - Already exists",
    "7 - Permission denied",
    "8 - Resource exhausted",
    "9 - Failed precondition",
    "10 - Aborted",
    "11 - Out of range",
    "12 - Unimplemented",
    "13 - Internal",
    "14 - Unavailable",
    "15 - Data loss",
    "16 - Unauthenticated",
];

pub struct ResponseInput<'a> {
    pub method: &'a str,
    pub response: &'a str,
    pub interval_ms: &'a str,
    pub terminal_status: u32,
    pub metadata: &'a str,
}

pub fn prepare(schema: &GrpcSchema, input: ResponseInput<'_>) -> Result<GrpcCustomConfig, String> {
    let method = schema
        .methods
        .iter()
        .find(|method| method.path == input.method)
        .ok_or("Select a method from the loaded descriptors")?;
    if method.client_streaming {
        return Err("Custom client and bidirectional streaming responses are unsupported".into());
    }
    if input.metadata.len() > 8192 {
        return Err("Metadata JSON exceeds 8 KiB".into());
    }
    let metadata = serde_json::from_str(input.metadata)
        .map_err(|_| "Use a JSON array of [key, value] pairs for metadata")?;
    let response = if method.server_streaming {
        if input.response.len() > 256 * 1024 {
            return Err("Stream JSON exceeds 256 KiB".into());
        }
        let messages: Vec<&serde_json::value::RawValue> = serde_json::from_str(input.response)
            .map_err(|error| {
                format!(
                    "Server stream requires a JSON array of messages (line {}, column {})",
                    error.line(),
                    error.column()
                )
            })?;
        GrpcCustomResponse::ServerStream {
            messages: messages
                .into_iter()
                .map(|message| message.get().to_owned())
                .collect(),
            interval_ms: input
                .interval_ms
                .parse()
                .map_err(|_| "Interval requires whole milliseconds")?,
            terminal_status: input.terminal_status,
        }
    } else {
        if input.response.len() > 64 * 1024 {
            return Err("Unary JSON exceeds 64 KiB".into());
        }
        GrpcCustomResponse::Unary {
            json: input.response.to_owned(),
        }
    };
    let config = GrpcCustomConfig {
        descriptors: schema.descriptors.clone(),
        method: input.method.into(),
        response,
        metadata,
    };
    config.validate().map_err(|error| error.user_message())?;
    Ok(config)
}
