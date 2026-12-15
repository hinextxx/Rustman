use super::*;

pub(super) fn inspect(source: &Value, review: &mut Review) {
    if !source["openapi"]
        .as_str()
        .is_some_and(|v| v.starts_with("3.0."))
    {
        review.error(
            "/openapi",
            "Only OpenAPI 3.0 request generation is qualified by the current adapter.",
        );
        return;
    }
    review.warn("/", "Generates request templates, not a schema validator. Review required values and body examples before Send. Response schemas and documentation are not imported.");
    let Some(paths) = source["paths"].as_object() else {
        return;
    };
    for (index, (_, item)) in paths.iter().enumerate() {
        let path = format!("/paths/entry-{index}");
        if item.get("$ref").is_some() {
            review.error(
                &path,
                "Referenced path items are not resolved by the adapter.",
            );
            continue;
        }
        for method in [
            "get", "put", "post", "delete", "options", "head", "patch", "trace",
        ] {
            let Some(operation) = item.get(method) else {
                continue;
            };
            let location = format!("{path}/{method}");
            let servers = operation
                .get("servers")
                .filter(|v| v.as_array().is_some_and(|v| !v.is_empty()))
                .or_else(|| {
                    item.get("servers")
                        .filter(|v| v.as_array().is_some_and(|v| !v.is_empty()))
                })
                .or_else(|| source.get("servers"));
            if servers.and_then(Value::as_array).is_none_or(Vec::is_empty) {
                review.warn(
                    format!("{location}/servers"),
                    "No server endpoint is supplied; configure the imported URL before Send.",
                );
            } else if servers
                .and_then(Value::as_array)
                .is_some_and(|v| v.len() > 1)
            {
                review.warn(format!("{location}/servers"), "Only the first effective server is used; alternate endpoints are not imported.");
            }
            security(
                source,
                operation.get("security").or_else(|| source.get("security")),
                &location,
                review,
            );
            for (i, parameter) in array(item, "parameters")
                .iter()
                .chain(array(operation, "parameters"))
                .enumerate()
            {
                let at = format!("{location}/parameters/{i}");
                let Some(parameter) = resolve(source, parameter, "parameters") else {
                    review.error(at, "Unresolved parameter reference; external and chained references are not fetched.");
                    continue;
                };
                if parameter["in"].as_str() == Some("cookie") {
                    review.error(&at, "Cookie parameter serialization is not qualified; use an explicit Cookie header after adapting the source.");
                }
                if parameter.get("content").is_some()
                    || parameter.get("style").is_some()
                    || parameter.get("explode").is_some()
                    || parameter["allowReserved"].as_bool() == Some(true)
                    || parameter["allowEmptyValue"].as_bool() == Some(true)
                    || parameter["schema"].get("$ref").is_some()
                    || matches!(
                        parameter["schema"]["type"].as_str(),
                        Some("array" | "object")
                    )
                {
                    review.error(&at, "Complex or explicitly configured parameter serialization is not qualified; import will not guess the wire representation.");
                }
                if parameter["in"].as_str() == Some("header")
                    && parameter["name"].as_str().is_some_and(|v| {
                        matches!(
                            v.to_ascii_lowercase().as_str(),
                            "authorization" | "accept" | "content-type"
                        )
                    })
                {
                    review.error(&at, "This reserved header parameter is skipped by the adapter. Use the appropriate authentication or media-type setting instead.");
                }
                if parameter.get("examples").is_some() {
                    review.warn(&at, "Named parameter examples are not selected automatically; enter the intended value after importing.");
                }
            }
            if let Some(body) = operation.get("requestBody") {
                let at = format!("{location}/requestBody");
                let Some(body) = resolve(source, body, "requestBodies") else {
                    review.error(
                        at,
                        "Unresolved request-body reference; no body will be silently omitted.",
                    );
                    continue;
                };
                if let Some(content) = body["content"].as_object() {
                    if content.len() > 1 {
                        review.warn(&at, "Only application/json, or the first available media type, becomes the request body.");
                    }
                    if let Some((kind, media)) = content
                        .get_key_value("application/json")
                        .or_else(|| content.iter().next())
                    {
                        if kind != "application/json"
                            && !kind.starts_with("text/")
                            && !kind.ends_with("+json")
                        {
                            review.error(&at, "This body encoding is not qualified; form, multipart and binary schemas require explicit authoring.");
                        }
                        if media.get("example").is_none()
                            && media["schema"].get("example").is_none()
                            && media["schema"].get("default").is_none()
                        {
                            review.warn(&at, "The adapter supplies an empty body template; schema properties, references and named examples are not synthesized.");
                        }
                    }
                }
            }
        }
    }
}

fn resolve<'a>(source: &'a Value, value: &'a Value, group: &str) -> Option<&'a Value> {
    let Some(reference) = value.get("$ref") else {
        return Some(value);
    };
    let name = reference
        .as_str()?
        .strip_prefix(&format!("#/components/{group}/"))?;
    // The selected upstream adapter supports direct component names only.
    if name.contains(['/', '~']) {
        return None;
    }
    source
        .get("components")?
        .get(group)?
        .get(name)
        .filter(|v| v.get("$ref").is_none())
}

fn security(source: &Value, value: Option<&Value>, path: &str, review: &mut Review) {
    let Some(requirements) = value.and_then(Value::as_array).filter(|v| !v.is_empty()) else {
        return;
    };
    let at = format!("{path}/security");
    if requirements.len() != 1 || requirements[0].as_object().is_none_or(|v| v.len() > 1) {
        review.error(at, "Multiple authentication alternatives or combined schemes are not qualified. Select one explicitly in the source.");
        return;
    }
    let Some((name, _)) = requirements[0].as_object().and_then(|v| v.iter().next()) else {
        return;
    };
    let scheme = &source["components"]["securitySchemes"][name];
    if scheme["type"].as_str() != Some("http")
        || !scheme["scheme"]
            .as_str()
            .is_some_and(|v| v.eq_ignore_ascii_case("basic") || v.eq_ignore_ascii_case("bearer"))
    {
        review.error(at, "Only direct HTTP Basic/Bearer schemes are qualified in this importer. Other or unresolved schemes cannot be downgraded to no authentication.");
    } else {
        review.warn(at, "Authentication type is retained with empty credentials. Configure credentials explicitly before Send.");
    }
}
