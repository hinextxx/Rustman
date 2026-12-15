use serde_json::Value;

fn fields(value: &Value, required: &[&str], optional: &[&str]) -> bool {
    value.as_object().is_some_and(|object| {
        required.iter().all(|key| object.contains_key(*key))
            && object
                .keys()
                .all(|key| required.contains(&key.as_str()) || optional.contains(&key.as_str()))
    })
}
fn rows(value: &Value) -> bool {
    value.as_array().is_some_and(|rows| {
        rows.iter()
            .all(|row| fields(row, &["enabled", "data"], &[]))
    })
}
fn auth(value: &Value) -> bool {
    if value.as_str() == Some("no_auth") {
        return true;
    }
    if fields(value, &["basic_auth"], &[]) {
        return fields(&value["basic_auth"], &["username", "password"], &[]);
    }
    fields(value, &["bearer_token"], &[]) && fields(&value["bearer_token"], &["token"], &[])
}
fn body(value: &Value) -> bool {
    if value.as_str() == Some("no_body") {
        return true;
    }
    let Some(object) = value.as_object().filter(|object| object.len() == 1) else {
        return false;
    };
    let (kind, value) = object.iter().next().unwrap();
    match kind.as_str() {
        "form" | "multipart" => rows(value),
        "file" | "raw" | "json" | "xml" | "html" | "javascript" => value.is_string(),
        _ => false,
    }
}
pub(super) fn valid_request(value: &Value) -> bool {
    fields(
        value,
        &[
            "name", "url", "params", "headers", "auth", "scripts", "settings", "protocol",
        ],
        &["response"],
    ) && rows(&value["params"])
        && rows(&value["headers"])
        && auth(&value["auth"])
        && fields(
            &value["scripts"],
            &["pre_request_script", "post_request_script"],
            &[],
        )
        && fields(
            &value["settings"],
            &[
                "use_config_proxy",
                "allow_redirects",
                "timeout",
                "store_received_cookies",
                "pretty_print_response_content",
                "accept_invalid_certs",
                "accept_invalid_hostnames",
            ],
            &[],
        )
        && match value["protocol"]["type"].as_str() {
            Some("http" | "HTTP") => {
                fields(&value["protocol"], &["type", "method", "body"], &[])
                    && body(&value["protocol"]["body"])
            }
            Some("websocket" | "WEBSOCKET") => fields(&value["protocol"], &["type"], &["messages"]),
            _ => false,
        }
}
