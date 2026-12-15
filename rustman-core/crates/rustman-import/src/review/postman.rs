use super::*;
use std::collections::HashSet;

pub(super) fn collection(source: &Value, review: &mut Review) {
    review.warn("/", "Request inputs and folder structure are imported. Documentation, saved responses and Postman-specific UI metadata are not imported.");
    let mut stack = vec![(source, String::new(), 0)];
    let mut count = 0;
    while let Some((node, path, depth)) = stack.pop() {
        count += 1;
        if count > DEFAULT_MAX_IMPORT_ENTITIES || depth > 31 {
            review.error("/item", "Collection exceeds supported item count or depth; split the source instead of flattening it.");
            break;
        }
        auth(node.get("auth"), &format!("{path}/auth"), review);
        for (i, event) in array(node, "event").iter().enumerate() {
            if event.get("disabled").and_then(Value::as_bool) != Some(true)
                && event.get("script").is_some()
            {
                review.error(format!("{path}/event/{i}"), "Postman script APIs are not qualified for Rustman's runtime. Remove scripts before import and adapt them explicitly afterwards.");
            }
        }
        if !array(node, "variable").is_empty() {
            review.warn(format!("{path}/variable"), "Collection and folder variables become request-local rows. Future parent changes do not propagate.");
        }
        if let Some(request) = node.get("request") {
            let path = format!("{path}/request");
            if request.is_string() {
                review.error(path, "URL-only Postman request shorthand is not qualified for inherited authentication; use an explicit request object.");
                continue;
            }
            auth(request.get("auth"), &format!("{path}/auth"), review);
            if !array(&request["url"], "variable").is_empty() {
                review.error(format!("{path}/url/variable"), "Postman path variables require manual conversion to Rustman template variables.");
            }
            for field in ["proxy", "certificate", "event"] {
                if request.get(field).is_some_and(|v| !v.is_null()) {
                    review.error(format!("{path}/{field}"), "This request setting is not mapped. Configure it explicitly after removing it from the import source.");
                }
            }
            if request
                .get("protocolProfileBehavior")
                .is_some_and(|v| !v.is_null())
            {
                review.error(format!("{path}/protocolProfileBehavior"), "Transport behavior must be set on the request item, not inside the request object.");
            }
            for (i, parameter) in array(&request["url"], "query").iter().enumerate() {
                if !parameter.get("key").is_some_and(Value::is_string) {
                    review.error(format!("{path}/url/query/{i}"), "Query rows without a key are discarded by the adapter; correct the source before importing.");
                }
            }
            if let Some(headers) = request.get("header").and_then(Value::as_str) {
                if headers.lines().any(|line| !line.contains(':')) {
                    review.error(format!("{path}/header"), "A header line has no name/value separator; it cannot be discarded silently.");
                }
            }
            if request
                .get("body")
                .and_then(|b| b.get("disabled"))
                .and_then(Value::as_bool)
                == Some(true)
            {
                review.warn(
                    format!("{path}/body"),
                    "The disabled body is omitted; Rustman does not retain disabled body content.",
                );
            }
        }
        if let Some(behavior) = node
            .get("protocolProfileBehavior")
            .and_then(Value::as_object)
        {
            if node.get("request").is_none() && !behavior.is_empty() {
                review.error(format!("{path}/protocolProfileBehavior"), "Inherited collection/folder transport behavior is not mapped. Set it explicitly on each request item before importing.");
            } else if behavior
                .keys()
                .any(|key| !matches!(key.as_str(), "followRedirects" | "disableCookies"))
            {
                review.error(format!("{path}/protocolProfileBehavior"), "Unsupported transport behavior must be removed or configured explicitly; it is not silently ignored.");
            }
        }
        stack.extend(
            array(node, "item")
                .iter()
                .enumerate()
                .rev()
                .map(|(i, child)| (child, format!("{path}/item/{i}"), depth + 1)),
        );
    }
}

fn auth(value: Option<&Value>, path: &str, review: &mut Review) {
    let Some(value) = value.filter(|v| !v.is_null()) else {
        return;
    };
    if !matches!(
        value.get("type").and_then(Value::as_str),
        Some("noauth" | "basic" | "bearer")
    ) {
        review.error(path, "This authentication mode is unsupported by the Postman adapter. Import is blocked rather than changed to no authentication.");
    }
}

pub(super) fn environment(source: &Value, review: &mut Review) {
    let mut keys = HashSet::new();
    for (i, entry) in array(source, "values").iter().enumerate() {
        let path = format!("/values/{i}/key");
        let key = entry.get("key").and_then(Value::as_str).unwrap_or_default();
        if key.trim().is_empty() || key.trim().len() > 512 || !keys.insert(key.trim()) {
            review.error(path, "Environment keys must be nonempty, unique after trimming and at most 512 bytes. No entries will be silently dropped.");
        } else if key != key.trim() {
            review.warn(
                path,
                "Leading and trailing key whitespace will be removed. Values remain unchanged.",
            );
        }
        if !entry.get("value").is_some_and(Value::is_string) {
            review.warn(
                format!("/values/{i}/value"),
                "This non-string value is converted to text; null becomes an empty string.",
            );
        }
    }
    review.warn("/values", "Values are stored as plaintext. Disabled entries are retained as disabled; the active environment does not change.");
}
