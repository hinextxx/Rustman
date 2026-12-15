//! Request-only examples: no endpoints, credentials, descriptors or live state.
use super::{ExampleBody, ProtocolDefinition, StorageError, invalid};
use serde::{Deserialize, Serialize};

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "protocol", rename_all = "snake_case", deny_unknown_fields)]
pub enum OperationPayload {
    Captured(crate::captured_payload::CapturedPayload),
    Graphql {
        query: String,
        variables: String,
        operation_name: String,
    },
    Grpc {
        method: String,
        message: String,
    },
}

impl std::fmt::Debug for OperationPayload {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OperationPayload").finish_non_exhaustive()
    }
}

impl ExampleBody for OperationPayload {
    fn supports(protocol: &ProtocolDefinition) -> bool {
        matches!(
            protocol,
            ProtocolDefinition::Graphql(_) | ProtocolDefinition::Grpc(_) | ProtocolDefinition::Websocket(_) | ProtocolDefinition::Mqtt(_) | ProtocolDefinition::Tcp(_) | ProtocolDefinition::Udp(_) | ProtocolDefinition::Serial(_) | ProtocolDefinition::SocketIo(_)
        )
    }
    fn belongs_to(&self, protocol: &ProtocolDefinition) -> bool {
        if let Self::Captured(payload) = self { return payload.belongs_to(protocol); }
        matches!(
            (self, protocol),
            (Self::Graphql { .. }, ProtocolDefinition::Graphql(_))
                | (Self::Grpc { .. }, ProtocolDefinition::Grpc(_))
        )
    }
    fn validate_body(&self) -> Result<(), StorageError> {
        if let Self::Captured(payload) = self { return payload.validate().map_err(|error| invalid(&error)); }
        if let Self::Grpc { method, .. } = self {
            let parts: Vec<_> = method.trim_start_matches('/').split('/').collect();
            if parts.len() != 2
                || parts.iter().any(|part| {
                    part.is_empty() || part.chars().any(|c| c.is_control() || c.is_whitespace())
                })
            {
                return Err(invalid(
                    "Select a gRPC service/method before storing an example",
                ));
            }
        }
        // Incomplete drafts and templates remain authorable; execution validates them.
        Ok(())
    }
}
