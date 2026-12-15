use crate::script::{ScriptKeyValue, ScriptResponse, ScriptTestResult};

/// A completed transport is not proof of HTTP or assertion success.
pub fn response_warning(status: Option<&str>, failed_assertions: usize) -> Option<String> {
    let code = status.and_then(|status| status.split_whitespace().next())
        .and_then(|code| code.parse::<u16>().ok())
        .filter(|code| (400..600).contains(code));
    let mut notices = Vec::new();
    if let Some(code) = code {
        notices.push(format!("HTTP response status {code}"));
    }
    if failed_assertions > 0 {
        notices.push(format!("{failed_assertions} script assertion(s) failed"));
    }
    (!notices.is_empty()).then(|| format!("Request completed: {}", notices.join("; ")))
}

/// Completed response data; no widget state or transport-specific types cross this boundary.
#[derive(Default)]
pub struct HttpResponse {
    pub binary: Option<super::HttpBinaryBody>,
    pub attempt: Option<super::HttpAttemptInspection>,
    pub raw_body: Option<String>,
    pub status_code: Option<String>,
    pub duration: Option<String>,
    pub body: String,
    pub headers: Vec<(String, String)>,
    pub cookies: Option<String>,
    pub pre_request_console: Option<String>,
    pub post_request_console: Option<String>,
    pub test_results: Vec<ScriptTestResult>,
    pub image: Option<HttpResponseImage>,
}

pub struct HttpResponseImage {
    pub bytes: Vec<u8>,
    pub mime_type: String,
}

pub(super) fn response_snapshot(
    status_code: u16,
    status_text: &str,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
    duration_ms: u32,
    pretty_print: bool,
) -> HttpResponse {
    let content_type = headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("content-type"))
        .map(|(_, value)| value.split(';').next().unwrap_or(value).trim().to_ascii_lowercase());
    let mut raw_body = None;
    let mut binary = None;
    let (body, image) = if content_type
        .as_deref()
        .is_some_and(|value| value.starts_with("image/"))
    {
        (
            String::new(),
            Some(HttpResponseImage {
                bytes: body,
                mime_type: content_type.unwrap_or_else(|| "application/octet-stream".into()),
            }),
        )
    } else if super::binary::is_binary(&body, content_type.as_deref()) {
        let captured = super::HttpBinaryBody::capture(body, content_type.unwrap_or_else(|| "application/octet-stream".into()));
        let preview = captured.preview(super::BinaryDecoding::Hex).map(|p| p.text).unwrap_or_else(str::to_string);
        binary = Some(captured);
        (preview, None)
    } else {
        let mut text = String::from_utf8(body).expect("Text was checked before projection");
        if pretty_print && content_type.as_deref() == Some("application/json") {
            if let Ok(formatted) = crate::json_inspection::JsonDocument::parse(&text).and_then(|doc| doc.inspect("")) {
                if formatted != text { raw_body = Some(std::mem::replace(&mut text, formatted)); }
            }
        }
        (text, None)
    };
    let cookies = headers
        .iter()
        .filter(|(name, _)| name.eq_ignore_ascii_case("set-cookie"))
        .map(|(_, value)| value.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    HttpResponse {
        binary,
        raw_body,
        status_code: Some(if status_text.is_empty() {
            status_code.to_string()
        } else {
            format!("{status_code} {status_text}")
        }),
        duration: Some(format!("{duration_ms}ms")),
        body,
        headers,
        cookies: (!cookies.is_empty()).then_some(cookies),
        image,
        ..Default::default()
    }
}

pub(super) fn response_to_script(response: &HttpResponse) -> ScriptResponse {
    ScriptResponse {
        status_code: response.status_code.clone(),
        duration: response.duration.clone(),
        body: response.body.clone(),
        headers: response
            .headers
            .iter()
            .map(|(key, value)| ScriptKeyValue {
                enabled: true,
                key: key.clone(),
                value: value.clone(),
            })
            .collect(),
        cookies: response.cookies.clone(),
    }
}

pub(super) fn apply_script_response(response: &mut HttpResponse, script: ScriptResponse) {
    if script.body != response.body {
        response.binary = None;
        response.image = None;
        response.raw_body = None;
    }
    response.status_code = script.status_code;
    response.duration = script.duration;
    response.body = script.body;
    response.headers = script
        .headers
        .into_iter()
        .filter(|header| header.enabled)
        .map(|header| (header.key, header.value))
        .collect();
    response.cookies = script.cookies;
}

pub(super) fn status_response(status: &str, message: &str) -> HttpResponse {
    HttpResponse {
        status_code: Some(status.into()),
        body: message.into(),
        ..Default::default()
    }
}
