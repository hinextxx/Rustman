use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use rustman_domain::request::{
    Authorization, HttpBody, HttpDefinition, InputRow, ProtocolDefinition, RequestDefinition,
};

use crate::{
    check_input, http_method, import_name, ImportBundle, ImportCollection, ImportError,
    ImportLimits,
};

pub fn parse_curl(
    input: &str,
    collection_name: &str,
    request_name: &str,
    limits: ImportLimits,
) -> Result<ImportBundle, ImportError> {
    check_input(input, limits)?;
    let parsed = CurlInput::parse(input)?;
    let mut url = url::Url::parse(&parsed.url)
        .map_err(|error| ImportError::Invalid(format!("Invalid cURL URL: {error}")))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(ImportError::Invalid(
            "cURL import requires an HTTP URL".into(),
        ));
    }
    let parameters = url
        .query_pairs()
        .map(|(key, value)| InputRow {
            enabled: true,
            key: key.into_owned(),
            value: value.into_owned(),
        })
        .collect();
    url.set_query(None);
    url.set_fragment(None);

    let mut auth = Authorization::None;
    let mut content_type = None;
    let mut headers = Vec::new();
    for (name, value) in &parsed.headers {
        let value = value.as_str();
        if name.as_str().eq_ignore_ascii_case("authorization") {
            auth = authorization(value)?;
            if auth != Authorization::None {
                continue;
            }
        }
        if name.as_str().eq_ignore_ascii_case("content-type") {
            content_type = Some(value.to_string());
        }
        headers.push(InputRow {
            enabled: true,
            key: name.to_string(),
            value: value.to_string(),
        });
    }

    let body = curl_body(&parsed.body, content_type.as_deref());
    let definition = RequestDefinition {
        name: import_name(request_name, "Imported cURL Request"),
        protocol: ProtocolDefinition::Http(HttpDefinition {
            method: http_method(&parsed.method)?,
            url: url.into(),
            parameters,
            headers,
            body,
            auth,
            policy: rustman_domain::request::RequestPolicy {
                accept_invalid_certificates: parsed.insecure,
                accept_invalid_hostnames: parsed.insecure,
                follow_redirects: parsed.follow_redirects,
                timeout_ms: parsed.timeout_ms.unwrap_or_else(|| rustman_domain::request::RequestPolicy::default().timeout_ms),
                ..Default::default()
            },
            ..Default::default()
        }),
        variables: Vec::new(),
    };
    let mut root = ImportCollection::new(import_name(collection_name, "Imported cURL"));
    root.requests.push(definition);
    Ok(ImportBundle {
        root,
        warnings: Vec::new(),
    })
}

#[derive(Default)]
struct CurlInput {
    url: String,
    method: String,
    headers: Vec<(String, String)>,
    body: Vec<String>,
    insecure: bool,
    follow_redirects: bool,
    timeout_ms: Option<u32>,
}

impl CurlInput {
    fn parse(input: &str) -> Result<Self, ImportError> {
        // Shell quoting belongs to shlex. Import never expands variables, runs commands,
        // or reads @files. Unsupported transport options fail rather than losing semantics.
        let invalid = |message: &str| ImportError::Invalid(message.into());
        let words = shlex::split(input).ok_or_else(|| invalid("Invalid cURL shell quoting"))?;
        let mut words = words.into_iter();
        if words.next().as_deref() != Some("curl") {
            return Err(invalid("Expected a curl command"));
        }
        let mut parsed = Self::default();
        while let Some(word) = words.next() {
            // shlex yields an empty word for a standalone escaped line continuation.
            // Only skip it between options; empty option values remain meaningful.
            if word.is_empty() {
                continue;
            }
            let (option, inline) = if word.starts_with("--") {
                word.split_once('=')
                    .map_or((word.as_str(), None), |(key, value)| (key, Some(value)))
            } else {
                (word.as_str(), None)
            };
            let takes_value = matches!(
                option,
                "-X" | "--request"
                    | "-H"
                    | "--header"
                    | "-u"
                    | "--user"
                    | "-d"
                    | "--data"
                    | "--data-raw"
                    | "--data-binary"
                    | "--url"
                    | "-m"
                    | "--max-time"
            );
            let value = if takes_value {
                Some(
                    inline
                        .map(str::to_string)
                        .or_else(|| words.next())
                        .ok_or_else(|| invalid("Missing cURL option value"))?,
                )
            } else {
                if inline.is_some() {
                    return Err(invalid("Unsupported cURL option"));
                }
                None
            };
            match option {
                "-m" | "--max-time" => {
                    let seconds: f64 = value.unwrap().parse()
                        .map_err(|_| invalid("Invalid cURL timeout"))?;
                    let millis = seconds * 1000.0;
                    if !millis.is_finite() || millis < 1.0 || millis > f64::from(u32::MAX) {
                        return Err(invalid("cURL timeout must be between 1 ms and 4294967295 ms"));
                    }
                    parsed.timeout_ms = Some(millis.ceil() as u32);
                }
                "-X" | "--request" => parsed.method = value.unwrap(),
                "-H" | "--header" => {
                    let value = value.unwrap();
                    let (name, value) = value
                        .split_once(':')
                        .ok_or_else(|| invalid("Expected a name:value cURL header"))?;
                    let name = name.trim();
                    if name.is_empty()
                        || !name.bytes().all(|byte| {
                            byte.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&byte)
                        })
                        || value.contains(['\r', '\n'])
                    {
                        return Err(invalid("Invalid cURL header"));
                    }
                    parsed
                        .headers
                        .push((name.to_ascii_lowercase(), value.trim().to_string()));
                }
                "-u" | "--user" => {
                    let mut credentials = value.unwrap();
                    if !credentials.contains(':') {
                        credentials.push(':');
                    }
                    parsed.headers.push((
                        "authorization".into(),
                        format!("Basic {}", BASE64.encode(credentials)),
                    ));
                }
                "-d" | "--data" | "--data-raw" | "--data-binary" => {
                    let value = value.unwrap();
                    if option != "--data-raw" && value.starts_with('@') {
                        return Err(invalid(
                            "cURL @file input must be selected explicitly in the request editor",
                        ));
                    }
                    parsed.body.push(value);
                }
                "-k" | "--insecure" => parsed.insecure = true,
                "-L" | "--location" => parsed.follow_redirects = true,
                "-I" | "--head" => parsed.method = "HEAD".into(),
                "--url" => {
                    if !parsed.url.is_empty() {
                        return Err(invalid("Import supports one cURL URL"));
                    }
                    parsed.url = value.unwrap();
                }
                url if url.starts_with("http://") || url.starts_with("https://") => {
                    if !parsed.url.is_empty() {
                        return Err(invalid("Import supports one cURL URL"));
                    }
                    parsed.url = url.to_string();
                }
                _ => return Err(invalid("Unsupported cURL option or argument")),
            }
        }
        if parsed.method.is_empty() {
            parsed.method = if parsed.body.is_empty() {
                "GET"
            } else {
                "POST"
            }
            .into();
        }
        if !parsed.body.is_empty()
            && !parsed
                .headers
                .iter()
                .any(|(name, _)| name == "content-type")
        {
            parsed.headers.push((
                "content-type".into(),
                "application/x-www-form-urlencoded".into(),
            ));
        }
        Ok(parsed)
    }
}

fn authorization(value: &str) -> Result<Authorization, ImportError> {
    let Some((scheme, credentials)) = value.split_once(' ') else {
        return Ok(Authorization::None);
    };
    if scheme.eq_ignore_ascii_case("bearer") {
        return Ok(Authorization::Bearer {
            token: credentials.to_string(),
        });
    }
    if !scheme.eq_ignore_ascii_case("basic") {
        return Ok(Authorization::None);
    }
    let decoded = BASE64
        .decode(credentials.trim())
        .map_err(|error| ImportError::Invalid(format!("Invalid Basic authorization: {error}")))?;
    let decoded = String::from_utf8(decoded)
        .map_err(|_| ImportError::Invalid("Basic authorization is not UTF-8".into()))?;
    let (username, password) = decoded.split_once(':').unwrap_or((&decoded, ""));
    Ok(Authorization::Basic {
        username: username.to_string(),
        password: password.to_string(),
    })
}

fn curl_body(parts: &[String], content_type: Option<&str>) -> HttpBody {
    if parts.is_empty() {
        return HttpBody::None;
    }
    if content_type.is_some_and(|value| {
        value.split(';').next().is_some_and(|media| {
            media
                .trim()
                .eq_ignore_ascii_case("application/x-www-form-urlencoded")
        })
    }) {
        let joined = parts.join("&");
        return HttpBody::Form {
            rows: url::form_urlencoded::parse(joined.as_bytes())
                .map(|(key, value)| InputRow {
                    enabled: true,
                    key: key.into_owned(),
                    value: value.into_owned(),
                })
                .collect(),
        };
    }
    HttpBody::Text {
        content: parts.join("&"),
        media_type: content_type.map(str::to_string),
    }
}
