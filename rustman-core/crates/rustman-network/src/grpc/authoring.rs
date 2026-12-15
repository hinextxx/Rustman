//! Descriptor-driven inspection and templates, bounded before expanding messages.
use super::{invalid, schema};
use prost_reflect::{DynamicMessage, Kind, MessageDescriptor, SerializeOptions, Value};
use rustman_protocol_api::{ProtocolError, grpc::*};

const MAX_FIELDS: usize = 256;
const MAX_DEPTH: usize = 8;

pub(super) fn describe(
    schema: &GrpcSchema,
    path: &str,
) -> Result<GrpcMethodDetails, ProtocolError> {
    let method = schema::method(schema, path)?;
    let mut result = GrpcMethodDetails {
        input_type: method.input().full_name().into(),
        output_type: method.output().full_name().into(),
        ..Default::default()
    };
    // Reserve each direction's share so a wide request cannot hide response fields.
    inspect_fields(method.input(), "", false, &mut vec![], MAX_FIELDS / 2, &mut result);
    let output_limit = result.fields.len() + MAX_FIELDS / 2;
    inspect_fields(method.output(), "", true, &mut vec![], output_limit, &mut result);
    Ok(result)
}

fn kind_label(kind: Kind) -> String {
    match kind {
        Kind::Message(message) => message.full_name().into(),
        Kind::Enum(value) => {
            let values = value
                .values()
                .take(12)
                .map(|v| v.name().to_string())
                .collect::<Vec<_>>();
            format!(
                "{} [{}{}]",
                value.full_name(),
                values.join(", "),
                if value.values().count() > 12 {
                    ", ..."
                } else {
                    ""
                }
            )
        }
        scalar => format!("{scalar:?}"),
    }
}

fn inspect_fields(
    desc: MessageDescriptor,
    prefix: &str,
    response: bool,
    ancestors: &mut Vec<String>,
    field_limit: usize,
    result: &mut GrpcMethodDetails,
) {
    if ancestors.len() == MAX_DEPTH || ancestors.iter().any(|name| name == desc.full_name()) {
        result.truncated = true;
        return;
    }
    ancestors.push(desc.full_name().into());
    for field in desc.fields() {
        if result.fields.len() == field_limit {
            result.truncated = true;
            break;
        }
        let path = format!("{prefix}{}", field.json_name());
        let cardinality = if field.is_map() {
            "map".into()
        } else if field.is_list() {
            "repeated".into()
        } else if let Some(oneof) = field.containing_oneof() {
            format!("oneof {}", oneof.name())
        } else {
            format!("{:?}", field.cardinality())
        };
        result.fields.push(GrpcField {
            response,
            path: path.clone(),
            field_type: kind_label(field.kind()),
            cardinality,
        });
        if let Kind::Message(child) = field.kind() {
            inspect_fields(child, &format!("{path}."), response, ancestors, field_limit, result);
        }
    }
    ancestors.pop();
}

pub(super) fn template(schema: &GrpcSchema, path: &str) -> Result<String, ProtocolError> {
    let method = schema::method(schema, path)?;
    let mut budget = MAX_FIELDS;
    let message = sample(method.input(), &mut vec![], &mut budget)?;
    let mut bytes = Vec::new();
    message
        .serialize_with_options(
            &mut serde_json::Serializer::pretty(&mut bytes),
            &SerializeOptions::new().skip_default_fields(false),
        )
        .map_err(|_| {
            invalid("This message requires explicit well-known-type JSON; inspect Schema")
        })?;
    if bytes.len() > MAX_GRPC_MESSAGE_BYTES {
        return Err(invalid("Request template exceeds 256 KiB"));
    }
    let text = String::from_utf8(bytes).map_err(|_| invalid("Invalid template encoding"))?;
    // Verify the exact template using the same protobuf JSON decoder as a real call.
    schema::message(method.input(), &text)?;
    Ok(text)
}

fn sample(
    desc: MessageDescriptor,
    ancestors: &mut Vec<String>,
    budget: &mut usize,
) -> Result<DynamicMessage, ProtocolError> {
    let mut message = DynamicMessage::new(desc.clone());
    ancestors.push(desc.full_name().into());
    for field in desc.fields() {
        if *budget == 0 {
            return Err(invalid(
                "Template exceeds 256 fields; use Schema to build a smaller message",
            ));
        }
        *budget -= 1;
        if field.is_list() || field.is_map() || field.containing_oneof().is_some() {
            continue;
        }
        if let Kind::Message(child) = field.kind() {
            if ancestors.len() >= MAX_DEPTH
                || ancestors.iter().any(|name| name == child.full_name())
            {
                if field.cardinality() == prost_reflect::Cardinality::Required {
                    return Err(invalid(
                        "Required recursive message cannot have a finite template",
                    ));
                }
                continue;
            }
            // Well-known messages use prost-reflect's standard JSON mapping too.
            message.set_field(&field, Value::Message(sample(child, ancestors, budget)?));
        }
    }
    ancestors.pop();
    Ok(message)
}
