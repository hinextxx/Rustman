use rustman_domain::request::{
    HttpBody, HttpDefinition, InputRow, ProtocolDefinition, RequestDefinition,
};
use serde::Deserialize;
use serde_json::Value;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Request {
    method: String,
    url: String,
    http_version: String,
    cookies: Vec<Value>,
    headers: Vec<Pair>,
    query_string: Vec<Pair>,
    post_data: Option<PostData>,
    headers_size: i64,
    body_size: i64,
    #[serde(rename = "comment")]
    _comment: Option<String>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Pair {
    name: String,
    value: String,
    #[serde(rename = "comment")]
    _comment: Option<String>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PostData {
    mime_type: String,
    text: Option<String>,
    params: Option<Vec<Pair>>,
    #[serde(rename = "comment")]
    _comment: Option<String>,
}

pub(super) fn convert(value: Value, name: String) -> Result<RequestDefinition, &'static str> {
    let request: Request = serde_json::from_value(value).map_err(|_| "Unsupported or invalid HAR request fields. File parts, request encoding and unknown request extensions are not qualified.")?;
    if !matches!(
        request.method.as_str(),
        "GET" | "POST" | "PUT" | "PATCH" | "DELETE" | "HEAD" | "OPTIONS" | "TRACE"
    ) {
        return Err("Unsupported HTTP request method");
    }
    if !matches!(
        request.http_version.as_str(),
        "HTTP/1.0" | "HTTP/1.1" | "HTTP/2" | "HTTP/2.0" | "h2"
    ) {
        return Err(
            "Unsupported recorded HTTP version; import does not reproduce the browser transport",
        );
    }
    if request.body_size < -1
        || request.headers_size < -1
        || request.headers.len() > 512
        || request.query_string.len() > 2048
    {
        return Err("Invalid HAR sizes or header/query count limits exceeded");
    }
    let url = url::Url::parse(&request.url).map_err(|_| "Invalid absolute HTTP endpoint")?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
        || request.url.chars().any(char::is_control)
    {
        return Err("Use an absolute HTTP(S) endpoint without user info, fragments or controls");
    }
    let query: Vec<_> = url
        .query_pairs()
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    if query
        != request
            .query_string
            .iter()
            .map(|p| (p.name.clone(), p.value.clone()))
            .collect::<Vec<_>>()
    {
        return Err(
            "HAR queryString differs from the decoded URL query; no ambiguous query is imported",
        );
    }
    let mut headers = Vec::new();
    let mut media_type: Option<String> = None;
    let mut content_length = None;
    let mut cookie = false;
    for pair in request.headers {
        let key = http::header::HeaderName::from_bytes(pair.name.as_bytes())
            .map_err(|_| "Invalid HTTP header name")?;
        http::header::HeaderValue::from_str(&pair.value)
            .map_err(|_| "Invalid HTTP header value")?;
        match key.as_str() {
            "content-encoding" | "transfer-encoding" | "trailer" | "upgrade" => {
                return Err(
                    "Encoded, chunked or upgraded requests cannot be reconstructed by this HAR subset",
                );
            }
            "content-type" if media_type.is_some() => {
                return Err("Multiple Content-Type headers are ambiguous");
            }
            "content-type" => media_type = Some(pair.value.clone()),
            "content-length" => {
                if !pair.value.bytes().all(|b| b.is_ascii_digit()) || pair.value.is_empty() {
                    return Err("Invalid Content-Length");
                }
                let length: usize = pair.value.parse().map_err(|_| "Invalid Content-Length")?;
                if content_length.replace(length).is_some() {
                    return Err("Multiple Content-Length headers are ambiguous");
                }
            }
            "cookie" => {
                cookie = true;
            }
            _ => {}
        }
        headers.push(InputRow {
            enabled: true,
            key: pair.name,
            value: pair.value,
        });
    }
    if !request.cookies.is_empty() && !cookie {
        return Err(
            "HAR cookie metadata has no explicit Cookie header; browser cookie serialization is not reconstructed",
        );
    }
    let (body, bytes) = body(request.post_data, media_type.as_deref(), request.body_size)?;
    if content_length.is_some_and(|n| n != bytes) {
        return Err("Content-Length does not match the reconstructed request body");
    }
    Ok(RequestDefinition {
        name,
        protocol: ProtocolDefinition::Http(HttpDefinition {
            method: crate::http_method(&request.method).map_err(|_| "Unsupported method")?,
            url: request.url,
            headers,
            body,
            ..Default::default()
        }),
        variables: Vec::new(),
    })
}
fn body(
    post: Option<PostData>,
    header_type: Option<&str>,
    size: i64,
) -> Result<(HttpBody, usize), &'static str> {
    let Some(post) = post else {
        if size != 0 {
            return Err(
                "Body is absent but HAR does not confirm bodySize = 0; missing/unknown capture is not an empty body",
            );
        }
        return Ok((HttpBody::None, 0));
    };
    let mime: mime::Mime = post
        .mime_type
        .parse()
        .map_err(|_| "Invalid HAR body MIME type")?;
    if mime
        .params()
        .any(|(k, v)| k != mime::CHARSET || v != mime::UTF_8)
    {
        return Err("Only UTF-8 text MIME parameters are qualified");
    }
    if let Some(header) = header_type {
        let header: mime::Mime = header.parse().map_err(|_| "Invalid Content-Type header")?;
        if header != mime {
            return Err("Content-Type and HAR postData MIME type disagree");
        }
    }
    let (content, form) = match (post.text, post.params) {
        (Some(text), None) => (text, false),
        (None, Some(params)) if mime.essence_str() == "application/x-www-form-urlencoded" => {
            if params.len() > 2048 {
                return Err("HAR form exceeds 2048 fields");
            }
            let mut encoder = url::form_urlencoded::Serializer::new(String::new());
            for param in params {
                encoder.append_pair(&param.name, &param.value);
            }
            (encoder.finish(), true)
        }
        _ => {
            return Err(
                "HAR body must contain either text or URL-encoded parameters, not both. Multipart/file bodies are unsupported",
            );
        }
    };
    let text_type = mime.type_() == mime::TEXT
        || matches!(
            mime.essence_str(),
            "application/json"
                | "application/xml"
                | "application/x-www-form-urlencoded"
                | "application/graphql"
        )
        || mime
            .suffix()
            .is_some_and(|suffix| suffix == mime::JSON || suffix == mime::XML);
    if !text_type || content.contains('\0') {
        return Err("Binary or unknown MIME request bodies are not qualified");
    }
    let bytes = content.len();
    if size < 0 || size as u64 != bytes as u64 {
        return Err(
            "Missing/unknown/truncated HAR body: bodySize must match the UTF-8 or reconstructed form bytes",
        );
    }
    // Serialize forms once through the existing URL library; keep the exact reviewed body.
    let media_type = if form {
        "application/x-www-form-urlencoded".into()
    } else {
        post.mime_type
    };
    Ok((
        HttpBody::Text {
            content,
            media_type: Some(media_type),
        },
        bytes,
    ))
}
