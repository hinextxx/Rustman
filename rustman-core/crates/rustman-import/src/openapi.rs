use openapiv3::{
    APIKeyLocation, Components, MediaType, OpenAPI, Operation, Parameter, ParameterData, PathItem,
    ReferenceOr, RequestBody, SecurityRequirement, SecurityScheme, Server,
};
use rustman_domain::request::{
    Authorization, HttpBody, HttpDefinition, InputRow, ProtocolDefinition, RequestDefinition,
};

use crate::{
    check_input, http_method, import_name, value_text, ImportBundle, ImportCollection, ImportError,
    ImportLimits,
};

pub fn parse_openapi(input: &str, limits: ImportLimits) -> Result<ImportBundle, ImportError> {
    check_input(input, limits)?;
    let source: OpenAPI =
        serde_yaml::from_str(input).map_err(|error| ImportError::Invalid(error.to_string()))?;
    let mut root = ImportCollection::new(import_name(&source.info.title, "Imported OpenAPI"));
    let mut groups: Vec<(String, Vec<RequestDefinition>)> = Vec::new();
    let mut warnings = Vec::new();
    let mut request_count = 0_usize;
    for (path, path_item) in source.paths.iter() {
        let ReferenceOr::Item(path_item) = path_item else {
            warnings.push(format!("Skipped unresolved OpenAPI path reference {path}"));
            continue;
        };
        for (method, operation) in path_item.iter() {
            request_count += 1;
            if request_count + 1 > limits.max_entities {
                return Err(ImportError::EntityLimitExceeded);
            }
            let request =
                operation_request(&source, path, path_item, method, operation, &mut warnings)?;
            if limits.max_depth == 0 || operation.tags.is_empty() {
                root.requests.push(request);
            } else {
                let tag = import_name(&operation.tags[0], "Other");
                if let Some((_, requests)) = groups.iter_mut().find(|(name, _)| name == &tag) {
                    requests.push(request);
                } else {
                    groups.push((tag, vec![request]));
                }
            }
        }
    }
    if request_count + groups.len() + 1 > limits.max_entities {
        return Err(ImportError::EntityLimitExceeded);
    }
    root.children = groups
        .into_iter()
        .map(|(name, requests)| ImportCollection {
            name,
            requests,
            children: Vec::new(),
        })
        .collect();
    Ok(ImportBundle { root, warnings })
}

fn operation_request(
    source: &OpenAPI,
    path: &str,
    path_item: &PathItem,
    method: &str,
    operation: &Operation,
    warnings: &mut Vec<String>,
) -> Result<RequestDefinition, ImportError> {
    let name = operation
        .summary
        .as_deref()
        .or(operation.operation_id.as_deref())
        .map_or_else(
            || format!("{} {path}", method.to_ascii_uppercase()),
            |name| import_name(name, "Imported Operation"),
        );
    let server = operation
        .servers
        .first()
        .or_else(|| path_item.servers.first())
        .or_else(|| source.servers.first());
    let url = operation_url(server, path);
    let mut parameters = Vec::new();
    let mut headers = Vec::new();
    let mut variables = Vec::new();
    for parameter in path_item.parameters.iter().chain(&operation.parameters) {
        let Some(parameter) = resolve_parameter(source.components.as_ref(), parameter) else {
            warnings.push("Skipped an unresolved OpenAPI parameter reference".into());
            continue;
        };
        apply_parameter(parameter, &mut parameters, &mut headers, &mut variables);
    }
    let auth = apply_security(
        source.components.as_ref(),
        operation.security.as_ref().or(source.security.as_ref()),
        &mut parameters,
        &mut headers,
        warnings,
    );
    let body = operation
        .request_body
        .as_ref()
        .and_then(|body| resolve_request_body(source.components.as_ref(), body))
        .map(request_body)
        .unwrap_or(HttpBody::None);
    Ok(RequestDefinition {
        name: import_name(&name, "Imported Operation"),
        protocol: ProtocolDefinition::Http(HttpDefinition {
            method: http_method(method)?,
            url,
            parameters,
            headers,
            body,
            auth,
            ..Default::default()
        }),
        variables,
    })
}

fn operation_url(server: Option<&Server>, path: &str) -> String {
    let mut base = server.map(|server| server.url.clone()).unwrap_or_default();
    if let Some(server) = server {
        for (name, variable) in server.variables.as_ref().into_iter().flatten() {
            base = base.replace(&format!("{{{name}}}"), &variable.default);
        }
    }
    let path = path.replace('{', "{{").replace('}', "}}");
    if base.is_empty() {
        return path;
    }
    format!(
        "{}/{}",
        base.trim_end_matches('/'),
        path.trim_start_matches('/')
    )
}

fn resolve_parameter<'a>(
    components: Option<&'a Components>,
    value: &'a ReferenceOr<Parameter>,
) -> Option<&'a Parameter> {
    match value {
        ReferenceOr::Item(value) => Some(value),
        ReferenceOr::Reference { reference } => reference
            .strip_prefix("#/components/parameters/")
            .and_then(|name| components?.parameters.get(name))
            .and_then(ReferenceOr::as_item),
    }
}

fn resolve_request_body<'a>(
    components: Option<&'a Components>,
    value: &'a ReferenceOr<RequestBody>,
) -> Option<&'a RequestBody> {
    match value {
        ReferenceOr::Item(value) => Some(value),
        ReferenceOr::Reference { reference } => reference
            .strip_prefix("#/components/requestBodies/")
            .and_then(|name| components?.request_bodies.get(name))
            .and_then(ReferenceOr::as_item),
    }
}

fn apply_parameter(
    parameter: &Parameter,
    parameters: &mut Vec<InputRow>,
    headers: &mut Vec<InputRow>,
    variables: &mut Vec<InputRow>,
) {
    let (data, destination) = match parameter {
        Parameter::Query { parameter_data, .. } => (parameter_data, 0),
        Parameter::Header { parameter_data, .. } => (parameter_data, 1),
        Parameter::Path { parameter_data, .. } => (parameter_data, 2),
        Parameter::Cookie { parameter_data, .. } => (parameter_data, 3),
    };
    let row = InputRow {
        enabled: data.required,
        key: data.name.clone(),
        value: parameter_value(data),
    };
    match destination {
        0 => replace_row(parameters, row),
        1 if !matches!(
            data.name.to_ascii_lowercase().as_str(),
            "accept" | "content-type" | "authorization"
        ) =>
        {
            replace_row(headers, row)
        }
        2 => replace_row(variables, row),
        3 => replace_row(
            headers,
            InputRow {
                enabled: row.enabled,
                key: "Cookie".into(),
                value: format!("{}={}", row.key, row.value),
            },
        ),
        _ => {}
    }
}

fn parameter_value(data: &ParameterData) -> String {
    data.example
        .as_ref()
        .or_else(|| match &data.format {
            openapiv3::ParameterSchemaOrContent::Schema(ReferenceOr::Item(schema)) => schema
                .schema_data
                .example
                .as_ref()
                .or(schema.schema_data.default.as_ref()),
            openapiv3::ParameterSchemaOrContent::Content(content) => {
                content.values().find_map(|media| media.example.as_ref())
            }
            _ => None,
        })
        .map(value_text)
        .unwrap_or_default()
}

fn replace_row(rows: &mut Vec<InputRow>, row: InputRow) {
    if let Some(existing) = rows
        .iter_mut()
        .find(|existing| existing.key.eq_ignore_ascii_case(&row.key))
    {
        *existing = row;
    } else {
        rows.push(row);
    }
}

fn request_body(body: &RequestBody) -> HttpBody {
    let selected = body
        .content
        .get("application/json")
        .map(|media| ("application/json", media))
        .or_else(|| {
            body.content
                .first()
                .map(|(kind, media)| (kind.as_str(), media))
        });
    let Some((media_type, media)) = selected else {
        return HttpBody::None;
    };
    HttpBody::Text {
        content: media_example(media, media_type),
        media_type: Some(media_type.to_string()),
    }
}

fn media_example(media: &MediaType, media_type: &str) -> String {
    let value = media
        .example
        .as_ref()
        .or_else(|| match media.schema.as_ref() {
            Some(ReferenceOr::Item(schema)) => schema
                .schema_data
                .example
                .as_ref()
                .or(schema.schema_data.default.as_ref()),
            _ => None,
        });
    match value {
        Some(value) if media_type.contains("json") => {
            serde_json::to_string_pretty(value).unwrap_or_else(|_| value_text(value))
        }
        Some(value) => value_text(value),
        None if media_type.contains("json") => "{}".into(),
        None => String::new(),
    }
}

fn apply_security(
    components: Option<&Components>,
    security: Option<&Vec<SecurityRequirement>>,
    _parameters: &mut Vec<InputRow>,
    _headers: &mut Vec<InputRow>,
    warnings: &mut Vec<String>,
) -> Authorization {
    let Some(name) = security
        .and_then(|requirements| requirements.first())
        .and_then(|requirement| requirement.keys().next())
    else {
        return Authorization::None;
    };
    let Some(scheme) = components
        .and_then(|components| components.security_schemes.get(name))
        .and_then(ReferenceOr::as_item)
    else {
        warnings.push(format!("Skipped unresolved OpenAPI security scheme {name}"));
        return Authorization::None;
    };
    match scheme {
        SecurityScheme::HTTP { scheme, .. } if scheme.eq_ignore_ascii_case("basic") => {
            Authorization::Basic {
                username: String::new(),
                password: String::new(),
            }
        }
        SecurityScheme::HTTP { scheme, .. } if scheme.eq_ignore_ascii_case("bearer") => {
            Authorization::Bearer {
                token: String::new(),
            }
        }
        SecurityScheme::APIKey { location, name, .. } => {
            use rustman_domain::authentication::{ApiKeyAuth, ApiKeyPlacement};
            let placement = match location {
                APIKeyLocation::Query => ApiKeyPlacement::Query,
                APIKeyLocation::Header => ApiKeyPlacement::Header,
                APIKeyLocation::Cookie => {
                    warnings.push("Cookie API key authentication is unsupported; configure the Cookie header explicitly".into());
                    return Authorization::None;
                }
            };
            warnings.push("API key value must be configured for this session before sending".into());
            Authorization::ApiKey(ApiKeyAuth { key: name.clone(), placement, ..Default::default() })
        }
        _ => {
            warnings.push(format!(
                "Imported unsupported OpenAPI security scheme {name} as no auth"
            ));
            Authorization::None
        }
    }
}
