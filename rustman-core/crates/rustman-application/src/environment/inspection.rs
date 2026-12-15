//! Bounded declarative inspection. Results contain names and states, never values.
use super::{DynamicValues, TemplateContext, TemplateError, TemplateLimits, PLACEHOLDER};
use crate::domain::{
    catalog::Environment,
    request::{
        Authorization, HeaderAuthKind, HttpBody, InputRow, PartValue, ProtocolDefinition,
        RequestDefinition,
    },
};
use std::collections::BTreeSet;

pub struct TemplateField {
    pub name: String,
    pub input: String,
}

#[derive(Clone, Debug)]
pub struct VariableInspection {
    pub definitions: Vec<VariableDefinitionInspection>,
    pub fields: Vec<FieldInspection>,
}

#[derive(Clone, Debug)]
pub struct VariableDefinitionInspection {
    pub name: String,
    pub scope: &'static str,
    pub row: usize,
    pub state: &'static str,
    pub dependencies: Vec<String>,
    pub issue: Option<String>,
}

#[derive(Clone, Debug)]
pub struct FieldInspection {
    pub field: String,
    pub references: Vec<String>,
    pub issue: Option<String>,
}

fn names(input: &str) -> Vec<String> {
    PLACEHOLDER
        .captures_iter(input)
        .filter_map(|capture| capture.get(1).or_else(|| capture.get(2)))
        .map(|name| name.as_str().trim().to_owned())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

pub fn inspect(
    request: &[InputRow],
    environment: Option<&Environment>,
    fields: &[TemplateField],
    dynamic: DynamicValues,
) -> Result<VariableInspection, String> {
    let environment_rows = environment
        .map(|environment| environment.entries.as_slice())
        .unwrap_or_default();
    let bytes = request
        .iter()
        .map(|row| row.key.len() + row.value.len())
        .sum::<usize>()
        + environment_rows
            .iter()
            .map(|row| row.key.len() + row.value.len())
            .sum::<usize>()
        + fields.iter().map(|field| field.input.len()).sum::<usize>();
    if bytes > 4 * 1024 * 1024
        || request.len() + environment_rows.len() > 4096
        || fields.len() > 256
    {
        return Err(
            "Variable inspection is limited to 4 MiB, 4096 definitions and 256 fields".into(),
        );
    }
    let context = TemplateContext::capture(
        environment_rows
            .iter()
            .filter(|row| row.enabled)
            .map(|row| (row.key.as_str(), row.value.as_str())),
        dynamic.clone(),
    )
    .with_precedence(
        request
            .iter()
            .filter(|row| row.enabled)
            .map(|row| (row.key.as_str(), row.value.as_str())),
    )
    .with_limits(TemplateLimits {
        output_bytes: 64 * 1024,
        ..Default::default()
    });
    let mut checks = 0;
    let mut check = |input: &str| {
        if names(input).is_empty() {
            return None;
        }
        if checks == 128 {
            return Some("Not checked: inspection work limit".to_owned());
        }
        checks += 1;
        match context.resolve(input) {
            Ok(_) => None,
            Err(TemplateError::ExpansionLimit) => {
                Some("Not checked: inspection expansion limit".into())
            }
            Err(error) => Some(error.to_string()),
        }
    };
    let field_results = fields
        .iter()
        .map(|field| FieldInspection {
            field: field.name.clone(),
            references: names(&field.input),
            issue: check(&field.input),
        })
        .collect();
    let dynamic_rows = [
        ("NOW", dynamic.now),
        ("TIMESTAMP", dynamic.timestamp),
        ("UUIDv4", dynamic.uuid_v4),
        ("UUIDv7", dynamic.uuid_v7),
    ];
    let rows = request
        .iter()
        .enumerate()
        .map(|(i, row)| {
            (
                "Request",
                i + 1,
                row.key.as_str(),
                row.value.as_str(),
                row.enabled,
            )
        })
        .chain(environment_rows.iter().enumerate().map(|(i, row)| {
            (
                "Environment",
                i + 1,
                row.key.as_str(),
                row.value.as_str(),
                row.enabled,
            )
        }))
        .chain(
            dynamic_rows
                .iter()
                .enumerate()
                .map(|(i, (key, value))| ("Dynamic", i + 1, *key, value.as_str(), true)),
        );
    let mut seen = BTreeSet::new();
    let definitions = rows
        .map(|(scope, row, name, value, enabled)| {
            let name = name.trim();
            let state = if name.is_empty() {
                "Ignored blank name"
            } else if !enabled {
                "Disabled"
            } else if seen.insert(name.to_owned()) {
                "Effective"
            } else {
                "Shadowed"
            };
            VariableDefinitionInspection {
                name: name.to_owned(),
                scope,
                row,
                state,
                dependencies: names(value),
                issue: (state == "Effective").then(|| check(value)).flatten(),
            }
        })
        .collect();
    Ok(VariableInspection {
        definitions,
        fields: field_results,
    })
}

fn rows(fields: &mut Vec<TemplateField>, label: &str, input: &[InputRow]) {
    for (index, row) in input.iter().enumerate().filter(|(_, row)| row.enabled) {
        fields.push(TemplateField {
            name: format!("{label} row {} key", index + 1),
            input: row.key.clone(),
        });
        fields.push(TemplateField {
            name: format!("{label} row {} value", index + 1),
            input: row.value.clone(),
        });
    }
}

pub fn request_fields(definition: &RequestDefinition) -> Vec<TemplateField> {
    let mut fields = Vec::new();
    let add = |fields: &mut Vec<TemplateField>, name: &str, input: &str| {
        fields.push(TemplateField {
            name: name.into(),
            input: input.into(),
        })
    };
    match &definition.protocol {
        ProtocolDefinition::Http(http) => {
            add(&mut fields, "Endpoint", &http.url);
            rows(&mut fields, "Parameters", &http.parameters);
            rows(&mut fields, "Headers", &http.headers);
            match &http.auth {
                Authorization::Basic { username, password } => {
                    add(&mut fields, "Basic username", username);
                    add(&mut fields, "Basic password", password);
                }
                Authorization::Bearer { token } => add(&mut fields, "Bearer token", token),
                _ => {}
            }
            match &http.body {
                HttpBody::None => {}
                HttpBody::Text {
                    content,
                    media_type,
                } => {
                    add(&mut fields, "Body", content);
                    if let Some(media_type) = media_type {
                        add(&mut fields, "Content type", media_type);
                    }
                }
                HttpBody::File { path } => add(&mut fields, "Body file path", path),
                HttpBody::Form { rows: input } => rows(&mut fields, "Form", input),
                HttpBody::Multipart { parts } => {
                    for (index, part) in parts.iter().enumerate().filter(|(_, part)| part.enabled) {
                        add(&mut fields, &format!("Part {} name", index + 1), &part.name);
                        match &part.value {
                            PartValue::Text { content } => {
                                add(&mut fields, &format!("Part {} text", index + 1), content)
                            }
                            PartValue::File { path, media_type }
                            | PartValue::NamedFile {
                                path, media_type, ..
                            } => {
                                add(&mut fields, &format!("Part {} file path", index + 1), path);
                                if let Some(media_type) = media_type {
                                    add(
                                        &mut fields,
                                        &format!("Part {} content type", index + 1),
                                        media_type,
                                    );
                                }
                                if let PartValue::NamedFile { file_name, .. } = &part.value {
                                    add(
                                        &mut fields,
                                        &format!("Part {} file name", index + 1),
                                        file_name,
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }
        ProtocolDefinition::Graphql(graphql) => {
            add(&mut fields, "Endpoint", &graphql.url);
            add(&mut fields, "Query", &graphql.query);
            add(&mut fields, "Variables JSON", &graphql.variables);
            add(
                &mut fields,
                "Connection initialization",
                &graphql.connection_init,
            );
            rows(&mut fields, "Headers", &graphql.headers);
            if graphql.auth.enabled {
                match graphql.auth.kind {
                    HeaderAuthKind::Basic => {
                        add(&mut fields, "Basic username", &graphql.auth.username);
                        if let Some(value) = graphql.auth.password.value() {
                            add(&mut fields, "Basic password", value);
                        }
                    }
                    HeaderAuthKind::Bearer | HeaderAuthKind::ApiKey => {
                        if let Some(value) = graphql.auth.token.value() {
                            add(&mut fields, "Authorization value", value);
                        }
                    }
                    HeaderAuthKind::None => {}
                }
            }
        }
        ProtocolDefinition::Grpc(grpc) => {
            add(&mut fields, "Endpoint", &grpc.endpoint);
            add(&mut fields, "Message", &grpc.message);
            rows(&mut fields, "Metadata", &grpc.metadata);
        }
        _ => {}
    }
    fields
}
