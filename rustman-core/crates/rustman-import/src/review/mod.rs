//! Conservative qualification around existing upstream format parsers.
//! Diagnostics contain structural locations and fixed messages, never source values.
mod openapi;
mod postman;

use crate::*;
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Curl,
    PostmanCollection,
    PostmanEnvironment,
    OpenApi,
    Har,
}
impl Format {
    pub fn label(self) -> &'static str {
        match self {
            Self::Curl => "cURL",
            Self::PostmanCollection => "Postman collection",
            Self::PostmanEnvironment => "Postman environment",
            Self::OpenApi => "OpenAPI",
            Self::Har => "HAR requests",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Severity {
    Warning,
    Error,
}

#[derive(Clone, Debug)]
pub struct Diagnostic {
    pub severity: Severity,
    pub path: String,
    pub message: &'static str,
}

#[derive(Clone)]
pub enum Payload {
    Collection(ImportBundle),
    Environment(ImportEnvironment),
}

pub struct Review {
    pub payload: Option<Payload>,
    pub diagnostics: Vec<Diagnostic>,
}

impl Review {
    pub(crate) fn new() -> Self {
        Self {
            payload: None,
            diagnostics: Vec::new(),
        }
    }
    fn add(&mut self, severity: Severity, path: impl Into<String>, message: &'static str) {
        if self.diagnostics.len() < 255 {
            self.diagnostics.push(Diagnostic {
                severity,
                path: path.into(),
                message,
            });
        } else if self.diagnostics.len() == 255 {
            self.diagnostics.push(Diagnostic { severity: Severity::Error, path: "/".into(), message: "Diagnostic limit exceeded; split or simplify the source before importing." });
        }
    }
    pub(crate) fn error(&mut self, path: impl Into<String>, message: &'static str) {
        self.add(Severity::Error, path, message);
    }
    pub(crate) fn warn(&mut self, path: impl Into<String>, message: &'static str) {
        self.add(Severity::Warning, path, message);
    }
    pub fn blocked(&self) -> bool {
        self.diagnostics
            .iter()
            .any(|d| d.severity == Severity::Error)
    }
}

pub fn review(input: &str, format: Format, collection: &str, request: &str) -> Review {
    let mut result = Review::new();
    if format == Format::Har {
        return match crate::har::HarCatalog::parse(input) {
            Ok(catalog) => catalog.review(&(0..catalog.entries().len()).collect::<Vec<_>>()),
            Err(message) => { result.error("/", message); result }
        };
    }
    if check_input(input, ImportLimits::default()).is_err() {
        result.error("/", "Input exceeds the 16 MiB limit.");
        return result;
    }
    if format != Format::Curl {
        let parsed = if format == Format::OpenApi {
            serde_yaml::from_str::<Value>(input).ok()
        } else {
            serde_json::from_str::<Value>(input).ok()
        };
        let Some(source) = parsed.filter(Value::is_object) else {
            result.error("/", "Invalid source document; check format and syntax. Parser details are withheld to protect values.");
            return result;
        };
        match format {
            Format::PostmanCollection => postman::collection(&source, &mut result),
            Format::PostmanEnvironment => postman::environment(&source, &mut result),
            Format::OpenApi => openapi::inspect(&source, &mut result),
            Format::Curl | Format::Har => unreachable!(),
        }
    }
    if result.blocked() {
        return result;
    }
    let limits = ImportLimits::default();
    let payload = match format {
        Format::Curl => parse_curl(input, collection, request, limits).map(Payload::Collection),
        Format::PostmanCollection => {
            parse_postman_collection(input, limits).map(Payload::Collection)
        }
        Format::PostmanEnvironment => {
            parse_postman_environment(input, false, true, limits).map(Payload::Environment)
        }
        Format::OpenApi => parse_openapi(input, limits).map(Payload::Collection),
        Format::Har => unreachable!(),
    };
    match payload {
        Ok(payload) => {
            if let Payload::Collection(bundle) = &payload {
                let mut stack = vec![(&bundle.root, "/collection".to_owned())];
                while let Some((collection, path)) = stack.pop() {
                    for (index, request) in collection.requests.iter().enumerate() {
                        if let rustman_domain::request::ProtocolDefinition::Http(http) = &request.protocol {
                            let path = format!("{path}/requests/{index}");
                            if http.policy.accept_invalid_certificates || http.policy.accept_invalid_hostnames {
                                result.error(path.clone(), "Source disables TLS verification. Remove that option before importing; configure any exception explicitly in the client.");
                            }
                            if matches!(http.body, rustman_domain::request::HttpBody::File { .. } | rustman_domain::request::HttpBody::Multipart { .. }) {
                                result.warn(path, "File parts are references only; import does not read files. Review file locations before Send.");
                            }
                        }
                    }
                    stack.extend(collection.children.iter().enumerate().map(|(i,c)| (c, format!("{path}/children/{i}"))));
                }
            }
            let warnings = match &payload { Payload::Collection(v) => &v.warnings, Payload::Environment(v) => &v.warnings };
            if !warnings.is_empty() {
                result.error("/", "The format adapter reported an additional unsupported conversion. Revise the source; no partial import is allowed.");
            }
            if !result.blocked() { result.payload = Some(payload); }
        }
        Err(_) => result.error("/", "The adapter rejected this input. Check syntax and supported options; values and parser excerpts are not shown."),
    }
    result
}

fn array<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    value
        .get(key)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
}
