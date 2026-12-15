//! Deterministic request-code generation from fully prepared native HTTP input.

use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use rustman_domain::request::HttpMethod;
use rustman_protocol_api::{HttpBodyPayload, HttpConnectionConfig, HttpMultipartPart, ProtocolConfig, ProtocolOperation};
use url::Url;

use crate::preparation::PreparedRequest;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum RequestExportFormat {
    #[default]
    Http,
    Curl,
    PhpGuzzle,
    NodeJsAxios,
    RustReqwest,
}

impl RequestExportFormat {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Http => "HTTP",
            Self::Curl => "cURL",
            Self::PhpGuzzle => "PHP Guzzle",
            Self::NodeJsAxios => "Node Axios",
            Self::RustReqwest => "Rust Reqwest",
        }
    }

    pub const fn extension(self) -> &'static str {
        match self {
            Self::Http => "http",
            Self::Curl => "sh",
            Self::PhpGuzzle => "php",
            Self::NodeJsAxios => "js",
            Self::RustReqwest => "rs",
        }
    }
}

impl std::fmt::Display for RequestExportFormat {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.label())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ExportError {
    #[error("Code export cannot preserve selected TLS profiles")]
    TlsProfile,
    #[error("Only prepared HTTP requests can be exported")]
    UnsupportedProtocol,
    #[error("Prepared HTTP URL is invalid")]
    InvalidUrl,
    #[error("Text export cannot represent this binary body; choose Rust Reqwest, Node Axios, or PHP Guzzle")]
    BinaryTextBody,
}

pub fn export_prepared_request(
    format: RequestExportFormat,
    request: &PreparedRequest,
) -> Result<String, ExportError> {
    let ProtocolOperation::HttpRequest {
        method,
        url,
        headers,
        body,
    } = &request.operation
    else {
        return Err(ExportError::UnsupportedProtocol);
    };
    let url = Url::parse(url).map_err(|_| ExportError::InvalidUrl)?;
    if matches!(format, RequestExportFormat::Curl | RequestExportFormat::Http) {
        let (bytes, _) = encoded_body(body);
        if std::str::from_utf8(&bytes).is_err()
            || (format == RequestExportFormat::Curl && bytes.contains(&0))
        {
            return Err(ExportError::BinaryTextBody);
        }
    }
    let ProtocolConfig::Http(config) = &request.config else {
        return Err(ExportError::UnsupportedProtocol);
    };
    if config.tls.is_some() { return Err(ExportError::TlsProfile); }
    Ok(match format {
        RequestExportFormat::Http => raw_http(*method, &url, headers, body),
        RequestExportFormat::Curl => curl(*method, &url, headers, body, config),
        RequestExportFormat::PhpGuzzle => php_guzzle(*method, &url, headers, body),
        RequestExportFormat::NodeJsAxios => node_axios(*method, &url, headers, body),
        RequestExportFormat::RustReqwest => rust_reqwest(*method, &url, headers, body),
    })
}

fn raw_http(
    method: HttpMethod,
    url: &Url,
    headers: &[(String, String)],
    body: &HttpBodyPayload,
) -> String {
    let target = match url.query() {
        Some(query) => format!("{}?{query}", url.path()),
        None => url.path().to_string(),
    };
    let host = match url.port() {
        Some(port) => format!("{}:{port}", url.host_str().unwrap_or("localhost")),
        None => url.host_str().unwrap_or("localhost").to_string(),
    };
    let (body, content_type) = encoded_body(body);
    let mut output = format!("{} {target} HTTP/1.1\nHost: {host}", method_name(method));
    append_headers(&mut output, headers, "\n", "", "");
    if let Some(content_type) = content_type {
        output.push_str(&format!("\nContent-Type: {content_type}"));
    }
    if !body.is_empty() {
        output.push_str(&format!("\nContent-Length: {}\n\n", body.len()));
        output.push_str(&String::from_utf8_lossy(&body));
    }
    output
}

fn curl(
    method: HttpMethod,
    url: &Url,
    headers: &[(String, String)],
    body: &HttpBodyPayload,
    config: &HttpConnectionConfig,
) -> String {
    let (body, content_type) = encoded_body(body);
    let mut output = format!(
        "curl --request {} {}",
        method_name(method),
        shell_quote(url.as_str())
    );
    if config.follow_redirects {
        output.push_str(" --location");
    }
    output.push_str(&format!(" --max-time {}.{:03}", config.timeout_ms / 1000, config.timeout_ms % 1000));
    for (name, value) in headers {
        output.push_str(&format!(
            " \\\n  --header {}",
            shell_quote(&format!("{name}: {value}"))
        ));
    }
    if let Some(content_type) = content_type {
        output.push_str(&format!(
            " \\\n  --header {}",
            shell_quote(&format!("Content-Type: {content_type}"))
        ));
    }
    if !body.is_empty() {
        output.push_str(&format!(
            " \\\n  --data-binary {}",
            shell_quote(&String::from_utf8_lossy(&body))
        ));
    }
    output
}

fn php_guzzle(
    method: HttpMethod,
    url: &Url,
    headers: &[(String, String)],
    body: &HttpBodyPayload,
) -> String {
    let (body, content_type) = encoded_body(body);
    let mut all_headers = headers.to_vec();
    if let Some(content_type) = content_type {
        all_headers.push(("Content-Type".into(), content_type));
    }
    let headers = all_headers
        .iter()
        .map(|(name, value)| format!("        {} => {},", php_quote(name), php_quote(value)))
        .collect::<Vec<_>>()
        .join("\n");
    let body = if body.is_empty() {
        String::new()
    } else {
        format!(
            "\n    'body' => base64_decode({}),",
            php_quote(&BASE64.encode(body))
        )
    };
    format!(
        "<?php\n\n$client = new GuzzleHttp\\Client();\n$response = $client->request({}, {}, [\n    'headers' => [\n{headers}\n    ],{body}\n]);",
        php_quote(method_name(method)),
        php_quote(url.as_str()),
    )
}

fn node_axios(
    method: HttpMethod,
    url: &Url,
    headers: &[(String, String)],
    body: &HttpBodyPayload,
) -> String {
    let (body, content_type) = encoded_body(body);
    let mut all_headers = headers.to_vec();
    if let Some(content_type) = content_type {
        all_headers.push(("Content-Type".into(), content_type));
    }
    let headers = serde_json::to_string_pretty(
        &all_headers
            .into_iter()
            .collect::<std::collections::BTreeMap<_, _>>(),
    )
    .expect("string map serialization cannot fail");
    let data = if body.is_empty() {
        String::new()
    } else {
        format!(
            ",\n  data: Buffer.from({}, 'base64')",
            json(&BASE64.encode(body))
        )
    };
    format!(
        "import axios from 'axios';\n\nconst response = await axios({{\n  method: {},\n  url: {},\n  headers: {headers}{data}\n}});",
        json(&method_name(method).to_ascii_lowercase()),
        json(url.as_str()),
    )
}

fn rust_reqwest(
    method: HttpMethod,
    url: &Url,
    headers: &[(String, String)],
    body: &HttpBodyPayload,
) -> String {
    let (body, content_type) = encoded_body(body);
    let mut output = format!(
        "let client = reqwest::Client::new();\nlet response = client\n    .request(reqwest::Method::{}, {})",
        method_name(method),
        json(url.as_str())
    );
    for (name, value) in headers {
        output.push_str(&format!("\n    .header({}, {})", json(name), json(value)));
    }
    if let Some(content_type) = content_type {
        output.push_str(&format!(
            "\n    .header(reqwest::header::CONTENT_TYPE, {})",
            json(&content_type)
        ));
    }
    if !body.is_empty() {
        output.push_str(&format!("\n    .body(vec!{:?})", body));
    }
    output.push_str("\n    .send()\n    .await?;");
    output
}

fn encoded_body(body: &HttpBodyPayload) -> (Vec<u8>, Option<String>) {
    match body {
        HttpBodyPayload::Bytes(bytes) => (bytes.clone(), None),
        HttpBodyPayload::Multipart(parts) => {
            const BOUNDARY: &str = "rustman-generated-boundary";
            (
                encode_multipart(parts, BOUNDARY),
                Some(format!("multipart/form-data; boundary={BOUNDARY}")),
            )
        }
    }
}

fn encode_multipart(parts: &[HttpMultipartPart], boundary: &str) -> Vec<u8> {
    let mut body = Vec::new();
    for part in parts {
        body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
        body.extend_from_slice(
            format!(
                "Content-Disposition: form-data; name={}{}\r\n",
                quoted_header(&part.name),
                part.file_name
                    .as_deref()
                    .map(|name| format!("; filename={}", quoted_header(name)))
                    .unwrap_or_default()
            )
            .as_bytes(),
        );
        if let Some(media_type) = &part.media_type {
            body.extend_from_slice(format!("Content-Type: {media_type}\r\n").as_bytes());
        }
        body.extend_from_slice(b"\r\n");
        body.extend_from_slice(&part.data);
        body.extend_from_slice(b"\r\n");
    }
    body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    body
}

fn append_headers(
    output: &mut String,
    headers: &[(String, String)],
    prefix: &str,
    separator: &str,
    suffix: &str,
) {
    for (index, (name, value)) in headers.iter().enumerate() {
        output.push_str(prefix);
        output.push_str(name);
        output.push_str(": ");
        output.push_str(value);
        if index + 1 < headers.len() {
            output.push_str(separator);
        }
    }
    output.push_str(suffix);
}

fn method_name(method: HttpMethod) -> &'static str {
    match method {
        HttpMethod::Get => "GET",
        HttpMethod::Post => "POST",
        HttpMethod::Put => "PUT",
        HttpMethod::Patch => "PATCH",
        HttpMethod::Delete => "DELETE",
        HttpMethod::Options => "OPTIONS",
        HttpMethod::Head => "HEAD",
        HttpMethod::Trace => "TRACE",
        HttpMethod::Connect => "CONNECT",
    }
}

fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

fn php_quote(value: &str) -> String {
    format!("'{}'", value.replace('\\', "\\\\").replace('\'', "\\'"))
}

fn quoted_header(value: &str) -> String {
    format!("\"{}\"", value.replace(['\\', '"', '\r', '\n'], "_"))
}

fn json(value: &str) -> String {
    serde_json::to_string(value).expect("string serialization cannot fail")
}
