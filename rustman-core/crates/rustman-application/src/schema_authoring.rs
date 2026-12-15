//! Bounded, explicit draft edits. No discovery, execution or environment mutation.
use async_graphql_parser::{parse_query, types::DocumentOperations};
use serde_json::{Value, value::RawValue};
use std::collections::BTreeMap;

pub struct RootOperation {
    pub label: String,
    pub source: String,
    pub required_variables: Vec<String>,
}

fn name(text: &str) -> bool {
    text.len() <= 128
        && text
            .as_bytes()
            .first()
            .is_some_and(|c| c.is_ascii_alphabetic() || *c == b'_')
        && text.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
}
fn type_name(value: &Value, depth: usize) -> Option<String> {
    if depth > 10 {
        return None;
    }
    match value.get("kind")?.as_str()? {
        "NON_NULL" => Some(format!("{}!", type_name(value.get("ofType")?, depth + 1)?)),
        "LIST" => Some(format!("[{}]", type_name(value.get("ofType")?, depth + 1)?)),
        _ => value
            .get("name")?
            .as_str()
            .filter(|s| name(s))
            .map(str::to_string),
    }
}
fn leaf_kind(mut value: &Value) -> Option<&str> {
    for _ in 0..12 {
        let kind = value.get("kind")?.as_str()?;
        if !matches!(kind, "NON_NULL" | "LIST") {
            return Some(kind);
        }
        value = value.get("ofType")?;
    }
    None
}

pub fn graphql_root_operations(schema: &Value) -> Result<Vec<RootOperation>, &'static str> {
    let schema = schema
        .pointer("/data/__schema")
        .ok_or("No introspection schema loaded")?;
    let types = schema
        .get("types")
        .and_then(Value::as_array)
        .ok_or("Schema types unavailable")?;
    let mut result = Vec::new();
    for (operation, key) in [
        ("query", "queryType"),
        ("mutation", "mutationType"),
        ("subscription", "subscriptionType"),
    ] {
        let Some(root) = schema
            .get(key)
            .and_then(|v| v.get("name"))
            .and_then(Value::as_str)
        else {
            continue;
        };
        let Some(fields) = types
            .iter()
            .find(|v| v.get("name").and_then(Value::as_str) == Some(root))
            .and_then(|v| v.get("fields"))
            .and_then(Value::as_array)
        else {
            continue;
        };
        for field in fields {
            if result.len() == 512 {
                return Err("Schema authoring exceeds 512 root fields; use the schema explorer");
            }
            let Some(field_name) = field
                .get("name")
                .and_then(Value::as_str)
                .filter(|s| name(s))
            else {
                continue;
            };
            let Some(kind) = field.get("type").and_then(leaf_kind) else {
                continue;
            };
            let selection = match kind {
                "SCALAR" | "ENUM" => "",
                "OBJECT" | "INTERFACE" | "UNION" => " { __typename }",
                _ => continue,
            };
            let mut definitions = Vec::new();
            let mut arguments = Vec::new();
            for arg in field
                .get("args")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                if arg.pointer("/type/kind").and_then(Value::as_str) != Some("NON_NULL")
                    || !arg.get("defaultValue").is_none_or(Value::is_null)
                {
                    continue;
                }
                if definitions.len() == 64 {
                    return Err("Root field exceeds 64 required arguments");
                }
                let arg_name = arg
                    .get("name")
                    .and_then(Value::as_str)
                    .filter(|s| name(s))
                    .ok_or("Invalid schema argument name")?;
                let ty = arg
                    .get("type")
                    .and_then(|v| type_name(v, 0))
                    .ok_or("Unsupported schema argument type")?;
                definitions.push(format!("${arg_name}: {ty}"));
                arguments.push(format!("{arg_name}: ${arg_name}"));
            }
            let group = |items: &[String]| {
                if items.is_empty() {
                    String::new()
                } else {
                    format!("({})", items.join(", "))
                }
            };
            let source = format!(
                "{operation} Rustman_{operation}_{field_name}{} {{\n  {field_name}{}{selection}\n}}",
                group(&definitions),
                group(&arguments)
            );
            parse_query(&source).map_err(|_| "Schema produced an invalid operation")?;
            result.push(RootOperation {
                label: format!("{operation} / {field_name}"),
                source,
                required_variables: definitions,
            });
        }
    }
    Ok(result)
}

pub fn append_graphql_operation(current: &str, operation: &str) -> Result<String, &'static str> {
    if current.len().saturating_add(operation.len()) > 256 * 1024 - 2 {
        return Err("GraphQL document exceeds 256 KiB");
    }
    if !current.trim().is_empty() {
        let parsed =
            parse_query(current).map_err(|_| "Fix the existing query syntax before appending")?;
        if matches!(parsed.operations, DocumentOperations::Single(_)) {
            return Err("Name the existing anonymous operation before adding another operation");
        }
    }
    let next = if current.trim().is_empty() {
        operation.to_owned()
    } else {
        format!("{current}\n\n{operation}")
    };
    parse_query(&next).map_err(
        |_| "Operation name collides or combined query is invalid; rename the existing operation",
    )?;
    Ok(next)
}

fn result_type<'a>(schema: &'a Value, label: &str) -> Result<&'a Value, &'static str> {
    let (operation, field) = label.split_once(" / ").ok_or("Invalid operation selection")?;
    let root = match operation { "query" => "queryType", "mutation" => "mutationType", "subscription" => "subscriptionType", _ => return Err("Invalid operation kind") };
    let schema = schema.pointer("/data/__schema").ok_or("No schema loaded")?;
    let name = schema.pointer(&format!("/{root}/name")).and_then(Value::as_str).ok_or("Root type unavailable")?;
    let types = schema.get("types").and_then(Value::as_array).ok_or("Types unavailable")?;
    types.iter().find(|t| t.get("name").and_then(Value::as_str) == Some(name))
        .and_then(|t| t.get("fields")).and_then(Value::as_array)
        .and_then(|fields| fields.iter().find(|f| f.get("name").and_then(Value::as_str) == Some(field)))
        .and_then(|f| f.get("type")).ok_or("Selected field unavailable")
}

fn named_type(mut ty: &Value) -> Option<&str> {
    for _ in 0..12 {
        if !matches!(ty.get("kind")?.as_str()?, "LIST" | "NON_NULL") {
            return ty.get("name")?.as_str();
        }
        ty = ty.get("ofType")?;
    }
    None
}

/// Offer bounded branches whose nested fields need no required arguments.
/// Root arguments are handled by the existing operation generator.
pub fn graphql_selection_paths(schema: &Value, label: &str) -> Result<Vec<String>, &'static str> {
    fn walk(types: &[Value], ty: &Value, prefix: &str, depth: usize, paths: &mut Vec<String>) {
        if depth == 4 || paths.len() >= 256 { return; }
        let Some(fields) = types.iter().find(|t| t.get("name").and_then(Value::as_str) == named_type(ty))
            .and_then(|t| t.get("fields")).and_then(Value::as_array) else { return; };
        for field in fields.iter().take(256) {
            if paths.len() >= 256 { break; }
            let Some(field_name) = field.get("name").and_then(Value::as_str).filter(|n| name(n)) else { continue; };
            if field.get("args").and_then(Value::as_array).into_iter().flatten().any(|a|
                a.pointer("/type/kind").and_then(Value::as_str) == Some("NON_NULL") && a.get("defaultValue").is_none_or(Value::is_null)) { continue; }
            let Some(ty) = field.get("type") else { continue; };
            let path = if prefix.is_empty() { field_name.into() } else { format!("{prefix}.{field_name}") };
            match leaf_kind(ty) {
                Some("SCALAR" | "ENUM") => paths.push(path),
                Some("OBJECT" | "INTERFACE") => {
                    paths.push(format!("{path}.__typename"));
                    walk(types, ty, &path, depth + 1, paths);
                },
                _ => {},
            }
        }
    }
    let ty = result_type(schema, label)?;
    let mut paths = vec!["(default selection)".into()];
    let types = schema.pointer("/data/__schema/types").and_then(Value::as_array).ok_or("Types unavailable")?;
    walk(types, ty, "", 0, &mut paths);
    Ok(paths)
}

pub fn graphql_selected_operation(schema: &Value, label: &str, path: &str) -> Result<RootOperation, &'static str> {
    let mut operation = graphql_root_operations(schema)?.into_iter().find(|o| o.label == label).ok_or("Operation unavailable")?;
    if path != "(default selection)" {
        if !graphql_selection_paths(schema, label)?.iter().any(|p| p == path) { return Err("Selection is not offered by the loaded schema"); }
        let mut segments = path.split('.').rev();
        let mut selection = segments.next().ok_or("Empty selection")?.to_string();
        for segment in segments { selection = format!("{segment} {{ {selection} }}"); }
        operation.source = operation.source.replacen(" { __typename }", &format!(" {{ {selection} }}"), 1);
        validate_graphql_syntax(&operation.source).map_err(|_| "Invalid selected operation")?;
    }
    Ok(operation)
}

/// Add only absent variable keys, preserving the original JSON value spellings.
/// Null marks an unfilled input, not a valid default for a required variable.
pub fn prepare_graphql_variables(current: &str, definitions: &[String]) -> Result<String, &'static str> {
    let mut next: String = if current.trim().is_empty() { "{}".into() } else { current.into() };
    let fields: BTreeMap<String, &RawValue> = serde_json::from_str(&next).map_err(|_| "Variables must be a JSON object before preparation")?;
    let existing: Vec<String> = fields.keys().cloned().collect();
    crate::json_inspection::JsonDocument::parse(&next)?;
    for definition in definitions {
        let key = definition.strip_prefix('$').and_then(|d| d.split_once(':')).map(|(key, _)| key).filter(|key| name(key)).ok_or("Invalid variable definition")?;
        if !existing.iter().any(|k| k == key) {
            next = insert_json_field(&next, &format!("{{\"{key}\":null}}"), key)?;
        }
    }
    Ok(next)
}

pub fn validate_graphql_syntax(source: &str) -> Result<(), String> {
    if source.len() > 256 * 1024 {
        return Err("GraphQL document exceeds 256 KiB".into());
    }
    parse_query(source)
        .map(|_| ())
        .map_err(|error| format!("GraphQL syntax: {error}"))
}

/// Insert one absent top-level field without reserializing any existing value.
pub fn insert_json_field(
    current: &str,
    template: &str,
    field: &str,
) -> Result<String, &'static str> {
    crate::json_inspection::JsonDocument::parse(current)?;
    let current_fields: BTreeMap<String, &RawValue> =
        serde_json::from_str(current).map_err(|_| "Message must be a JSON object")?;
    if current_fields.contains_key(field) {
        return Err("Field already exists; no value was replaced");
    }
    if template.len() > 256 * 1024 {
        return Err("Template exceeds 256 KiB");
    }
    let fields: BTreeMap<String, &RawValue> = serde_json::from_str(template)
        .map_err(|_| "Template is not a JSON object; edit well-known types directly")?;
    let value = fields.get(field).ok_or(
        "Field is not in the generated template; inspect schema for oneof/recursive fields",
    )?;
    let end = current.rfind('}').ok_or("Message is not a JSON object")?;
    let key = serde_json::to_string(field).map_err(|_| "Invalid field name")?;
    let next = format!(
        "{}{}\n  {key}: {}\n{}",
        &current[..end],
        if current_fields.is_empty() { "" } else { "," },
        value.get(),
        &current[end..]
    );
    if next.len() > 64 * 1024 {
        return Err(
            "Targeted insertion supports messages up to 64 KiB; edit larger messages directly",
        );
    }
    crate::json_inspection::JsonDocument::parse(&next)?;
    Ok(next)
}
