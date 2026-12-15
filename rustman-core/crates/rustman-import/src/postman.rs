use parse_postman_collection::v2_1_0::{
    Auth, AuthAttribute, AuthType, Body, BodyClass, Event, FormParameterSrcUnion, HeaderUnion,
    Host, Items, Language, Mode, RequestClass, RequestUnion, Url,
};
use rustman_domain::request::{
    Authorization, HttpBody, HttpDefinition, InputRow, MultipartPart, PartValue,
    ProtocolDefinition, RequestDefinition, Scripts,
};

use crate::{
    check_input, http_method, import_name, value_text, ImportBundle, ImportCollection, ImportError,
    ImportLimits,
};

struct Traversal<'a> {
    limits: ImportLimits,
    entities: usize,
    warnings: &'a mut Vec<String>,
}

pub fn parse_postman_collection(
    input: &str,
    limits: ImportLimits,
) -> Result<ImportBundle, ImportError> {
    check_input(input, limits)?;
    let source = parse_postman_collection::from_reader(input.as_bytes())
        .map_err(|error| ImportError::Invalid(error.to_string()))?;
    let mut warnings = Vec::new();
    let mut traversal = Traversal {
        limits,
        entities: 1,
        warnings: &mut warnings,
    };
    let mut root = ImportCollection::new(import_name(&source.info.name, "Imported Postman"));
    let variables = variables(source.variable.as_deref());
    let scripts = event_scripts(source.event.as_deref());
    walk_items(
        &source.item,
        &mut root,
        source.auth.as_ref(),
        &scripts,
        &variables,
        0,
        0,
        &mut traversal,
    )?;
    Ok(ImportBundle { root, warnings })
}

#[allow(clippy::too_many_arguments)]
fn walk_items(
    items: &[Items],
    target: &mut ImportCollection,
    inherited_auth: Option<&Auth>,
    inherited_scripts: &Scripts,
    inherited_variables: &[InputRow],
    output_depth: u16,
    source_depth: u16,
    traversal: &mut Traversal<'_>,
) -> Result<(), ImportError> {
    if source_depth > 64 {
        return Err(ImportError::DepthLimitExceeded(64));
    }
    for item in items {
        let auth = item.auth.as_ref().or(inherited_auth);
        let scripts = merged_scripts(inherited_scripts, &event_scripts(item.event.as_deref()));
        let variables = merged_rows(inherited_variables, &variables(item.variable.as_deref()));
        if let Some(children) = item.item.as_deref() {
            if output_depth < traversal.limits.max_depth {
                count_entity(traversal)?;
                let mut child = ImportCollection::new(import_name(
                    item.name.as_deref().unwrap_or_default(),
                    "Imported Folder",
                ));
                walk_items(
                    children,
                    &mut child,
                    auth,
                    &scripts,
                    &variables,
                    output_depth + 1,
                    source_depth + 1,
                    traversal,
                )?;
                target.children.push(child);
            } else {
                walk_items(
                    children,
                    target,
                    auth,
                    &scripts,
                    &variables,
                    output_depth,
                    source_depth + 1,
                    traversal,
                )?;
            }
        } else if let Some(request) = item.request.as_ref() {
            count_entity(traversal)?;
            target.requests.push(postman_request(
                item,
                request,
                auth,
                scripts,
                variables,
                traversal.warnings,
            )?);
        }
    }
    Ok(())
}

fn count_entity(traversal: &mut Traversal<'_>) -> Result<(), ImportError> {
    traversal.entities += 1;
    if traversal.entities > traversal.limits.max_entities {
        return Err(ImportError::EntityLimitExceeded);
    }
    Ok(())
}

fn postman_request(
    item: &Items,
    request: &RequestUnion,
    inherited_auth: Option<&Auth>,
    scripts: Scripts,
    variables: Vec<InputRow>,
    warnings: &mut Vec<String>,
) -> Result<RequestDefinition, ImportError> {
    let name = import_name(item.name.as_deref().unwrap_or_default(), "Imported Request");
    let RequestUnion::RequestClass(request) = request else {
        let RequestUnion::String(url) = request else {
            unreachable!()
        };
        return Ok(RequestDefinition {
            name,
            protocol: ProtocolDefinition::Http(HttpDefinition {
                url: url.clone(),
                scripts,
                ..Default::default()
            }),
            variables,
        });
    };
    let (url, parameters) = request_url(request);
    let headers = request_headers(request.header.as_ref());
    let content_type = headers
        .iter()
        .find(|row| row.key.eq_ignore_ascii_case("content-type"))
        .map(|row| row.value.clone());
    let auth = request
        .auth
        .as_ref()
        .or(inherited_auth)
        .map(|auth| postman_auth(auth, warnings))
        .transpose()?
        .unwrap_or(Authorization::None);
    let behavior = item.protocol_profile_behavior.as_ref();
    Ok(RequestDefinition {
        name,
        protocol: ProtocolDefinition::Http(HttpDefinition {
            method: http_method(request.method.as_deref().unwrap_or("GET"))?,
            url,
            parameters,
            headers,
            body: request_body(request.body.as_ref(), content_type.as_deref()),
            auth,
            scripts,
            tls_profile: None,
            policy: rustman_domain::request::RequestPolicy {
                follow_redirects: behavior
                    .and_then(|value| value.follow_redirects)
                    .unwrap_or(true),
                store_received_cookies: !behavior
                    .and_then(|value| value.disable_cookies)
                    .unwrap_or(false),
                ..Default::default()
            },
        }),
        variables,
    })
}

fn request_url(request: &RequestClass) -> (String, Vec<InputRow>) {
    match request.url.as_ref() {
        None => (String::new(), Vec::new()),
        Some(Url::String(url)) => (url.clone(), Vec::new()),
        Some(Url::UrlClass(url)) => {
            let parameters = url
                .query
                .as_deref()
                .unwrap_or_default()
                .iter()
                .filter_map(|parameter| {
                    let key = parameter.key.as_ref()?;
                    Some(InputRow {
                        enabled: !parameter.disabled.unwrap_or(false),
                        key: key.clone(),
                        value: parameter.value.clone().unwrap_or_default(),
                    })
                })
                .collect::<Vec<_>>();
            let raw = url.raw.clone().unwrap_or_else(|| rebuilt_url(url));
            let raw = if parameters.is_empty() {
                raw
            } else {
                raw.split_once('?')
                    .map_or(raw.clone(), |(base, _)| base.to_string())
            };
            (raw, parameters)
        }
    }
}

fn rebuilt_url(url: &parse_postman_collection::v2_1_0::UrlClass) -> String {
    let host = match url.host.as_ref() {
        Some(Host::String(host)) => host.clone(),
        Some(Host::StringArray(host)) => host.join("."),
        None => String::new(),
    };
    let path = match url.path.as_ref() {
        Some(parse_postman_collection::v2_1_0::UrlPath::String(path)) => path.clone(),
        Some(parse_postman_collection::v2_1_0::UrlPath::UnionArray(path)) => path
            .iter()
            .filter_map(|part| match part {
                parse_postman_collection::v2_1_0::PathElement::String(part) => Some(part.clone()),
                parse_postman_collection::v2_1_0::PathElement::PathClass(part) => {
                    part.value.clone()
                }
            })
            .collect::<Vec<_>>()
            .join("/"),
        None => String::new(),
    };
    let scheme = url.protocol.as_deref().unwrap_or("https");
    let port = url
        .port
        .as_deref()
        .filter(|port| !port.is_empty())
        .map(|port| format!(":{port}"))
        .unwrap_or_default();
    format!("{scheme}://{host}{port}/{}", path.trim_start_matches('/'))
}

fn request_headers(headers: Option<&HeaderUnion>) -> Vec<InputRow> {
    match headers {
        None => Vec::new(),
        Some(HeaderUnion::HeaderArray(headers)) => headers
            .iter()
            .map(|header| InputRow {
                enabled: !header.disabled.unwrap_or(false),
                key: header.key.clone(),
                value: header.value.clone(),
            })
            .collect(),
        Some(HeaderUnion::String(headers)) => headers
            .lines()
            .filter_map(|line| line.split_once(':'))
            .map(|(key, value)| InputRow {
                enabled: true,
                key: key.trim().to_string(),
                value: value.trim().to_string(),
            })
            .collect(),
    }
}

fn request_body(body: Option<&Body>, content_type: Option<&str>) -> HttpBody {
    match body {
        None => HttpBody::None,
        Some(Body::String(content)) => HttpBody::Text {
            content: content.clone(),
            media_type: content_type.map(str::to_string),
        },
        Some(Body::BodyClass(body)) if body.disabled.unwrap_or(false) => HttpBody::None,
        Some(Body::BodyClass(body)) => body_class(body, content_type),
    }
}

fn body_class(body: &BodyClass, content_type: Option<&str>) -> HttpBody {
    match body.mode.as_ref() {
        Some(Mode::Raw) => HttpBody::Text {
            content: body.raw.clone().unwrap_or_default(),
            media_type: content_type.map(str::to_string).or_else(|| {
                body.options
                    .as_ref()
                    .and_then(|options| options.raw.as_ref())
                    .and_then(|raw| raw.language.as_ref())
                    .map(language_media_type)
                    .map(str::to_string)
            }),
        },
        Some(Mode::Urlencoded) => HttpBody::Form {
            rows: body
                .urlencoded
                .as_deref()
                .unwrap_or_default()
                .iter()
                .map(|row| InputRow {
                    enabled: !row.disabled.unwrap_or(false),
                    key: row.key.clone(),
                    value: row.value.clone().unwrap_or_default(),
                })
                .collect(),
        },
        Some(Mode::Formdata) => HttpBody::Multipart {
            parts: body
                .formdata
                .as_deref()
                .unwrap_or_default()
                .iter()
                .flat_map(|part| multipart_parts(part).into_iter())
                .collect(),
        },
        Some(Mode::File) => body
            .file
            .as_ref()
            .and_then(|file| file.src.clone())
            .map_or(HttpBody::None, |path| HttpBody::File { path }),
        None => body
            .raw
            .as_ref()
            .map_or(HttpBody::None, |content| HttpBody::Text {
                content: content.clone(),
                media_type: content_type.map(str::to_string),
            }),
    }
}

fn multipart_parts(part: &parse_postman_collection::v2_1_0::FormParameter) -> Vec<MultipartPart> {
    let enabled = !part.disabled.unwrap_or(false);
    match part.src.as_ref() {
        Some(FormParameterSrcUnion::File(path)) => vec![MultipartPart {
            enabled,
            name: part.key.clone(),
            value: PartValue::File {
                path: path.clone(),
                media_type: part.content_type.clone(),
            },
        }],
        Some(FormParameterSrcUnion::Files(paths)) => paths
            .iter()
            .map(|path| MultipartPart {
                enabled,
                name: part.key.clone(),
                value: PartValue::File {
                    path: path.clone(),
                    media_type: part.content_type.clone(),
                },
            })
            .collect(),
        None => vec![MultipartPart {
            enabled,
            name: part.key.clone(),
            value: PartValue::Text {
                content: part.value.clone().unwrap_or_default(),
            },
        }],
    }
}

fn language_media_type(language: &Language) -> &'static str {
    match language {
        Language::Json => "application/json",
        Language::Xml => "application/xml",
        Language::Html => "text/html",
        Language::Javascript => "text/javascript",
        Language::Text => "text/plain",
    }
}

fn postman_auth(auth: &Auth, warnings: &mut Vec<String>) -> Result<Authorization, ImportError> {
    match auth.auth_type {
        AuthType::Noauth => Ok(Authorization::None),
        AuthType::Basic => Ok(Authorization::Basic {
            username: auth_value(auth.basic.as_deref(), "username"),
            password: auth_value(auth.basic.as_deref(), "password"),
        }),
        AuthType::Bearer => Ok(Authorization::Bearer {
            token: auth_value(auth.bearer.as_deref(), "token"),
        }),
        ref unsupported => {
            warnings.push(format!(
                "Imported unsupported Postman authorization {unsupported:?} as no auth"
            ));
            Ok(Authorization::None)
        }
    }
}

fn auth_value(attributes: Option<&[AuthAttribute]>, key: &str) -> String {
    attributes
        .unwrap_or_default()
        .iter()
        .find(|attribute| attribute.key.eq_ignore_ascii_case(key))
        .and_then(|attribute| attribute.value.as_ref())
        .map(value_text)
        .unwrap_or_default()
}

fn variables(values: Option<&[parse_postman_collection::v2_1_0::Variable]>) -> Vec<InputRow> {
    values
        .unwrap_or_default()
        .iter()
        .filter_map(|variable| {
            let key = variable.key.as_ref().or(variable.id.as_ref())?;
            Some(InputRow {
                enabled: !variable.disabled.unwrap_or(false),
                key: key.clone(),
                value: variable.value.as_ref().map(value_text).unwrap_or_default(),
            })
        })
        .collect()
}

fn event_scripts(events: Option<&[Event]>) -> Scripts {
    let mut scripts = Scripts::default();
    for event in events.unwrap_or_default() {
        if event.disabled.unwrap_or(false) {
            continue;
        }
        let Some(script) = event
            .script
            .as_ref()
            .and_then(|script| script.exec.as_ref())
        else {
            continue;
        };
        let script = match script {
            Host::String(script) => script.clone(),
            Host::StringArray(lines) => lines.join("\n"),
        };
        match event.listen.as_str() {
            "prerequest" => append_script(&mut scripts.before, &script),
            "test" => append_script(&mut scripts.after, &script),
            _ => {}
        }
    }
    scripts
}

fn append_script(target: &mut Option<String>, script: &str) {
    if script.trim().is_empty() {
        return;
    }
    match target {
        Some(target) => {
            target.push('\n');
            target.push_str(script);
        }
        None => *target = Some(script.to_string()),
    }
}

fn merged_scripts(parent: &Scripts, child: &Scripts) -> Scripts {
    let mut merged = parent.clone();
    if let Some(before) = child.before.as_deref() {
        append_script(&mut merged.before, before);
    }
    if let Some(after) = child.after.as_deref() {
        append_script(&mut merged.after, after);
    }
    merged
}

fn merged_rows(parent: &[InputRow], child: &[InputRow]) -> Vec<InputRow> {
    let mut rows = parent.to_vec();
    for row in child {
        if let Some(existing) = rows.iter_mut().find(|existing| existing.key == row.key) {
            *existing = row.clone();
        } else {
            rows.push(row.clone());
        }
    }
    rows
}
