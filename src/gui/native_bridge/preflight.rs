//! Strict inspection of the current saved project only; never call load_or_import or apply_to.
#[path = "preflight/checked_json.rs"]
mod checked_json;
#[path = "preflight/shape.rs"]
mod shape;
use crate::gui::legacy::{LegacyMappingError, LegacyRequest};
use rustman_application::migration::*;
use serde::Deserialize;
use std::{collections::HashSet, path::PathBuf};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Project {
    version: u32,
    selected_environment: usize,
    collections: Vec<Collection>,
    environments: Vec<Environment>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Collection {
    name: String,
    #[serde(rename = "last_position")]
    last_position: Option<usize>,
    #[serde(rename = "path")]
    path: PathBuf,
    #[serde(rename = "file_format")]
    file_format: CollectionFileFormat,
    requests: Vec<checked_json::CheckedValue>,
}

#[derive(Deserialize)]
enum CollectionFileFormat {
    #[serde(alias = "json", alias = "JSON")]
    Json,
    #[serde(alias = "yaml", alias = "YAML")]
    Yaml,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Environment {
    name: String,
    #[serde(deserialize_with = "unique_entries")]
    values: Vec<(String, String)>,
    #[serde(rename = "path")]
    path: PathBuf,
}

pub(crate) fn metadata(bytes: &str) -> Result<LegacyDesktopMetadata, PreviewError> {
    let project: Project = serde_json::from_str(bytes).map_err(|_| PreviewError::InvalidSource)?;
    if project.version != 1 {
        return Err(PreviewError::InvalidSource);
    }
    let path = |path: PathBuf| {
        path.into_os_string()
            .into_string()
            .map_err(|_| PreviewError::InvalidSource)
    };
    Ok(LegacyDesktopMetadata {
        collections: project
            .collections
            .into_iter()
            .enumerate()
            .map(|(source_index, collection)| {
                Ok(LegacyCollectionMetadata {
                    source_index,
                    last_position: collection.last_position,
                    path: path(collection.path)?,
                    format: match collection.file_format {
                        CollectionFileFormat::Json => LegacyCollectionFormat::Json,
                        CollectionFileFormat::Yaml => LegacyCollectionFormat::Yaml,
                    },
                })
            })
            .collect::<Result<_, PreviewError>>()?,
        environment_paths: project
            .environments
            .into_iter()
            .enumerate()
            .map(|(source_index, environment)| {
                Ok(LegacyEnvironmentPath {
                    source_index,
                    path: path(environment.path)?,
                })
            })
            .collect::<Result<_, PreviewError>>()?,
    })
}

pub(crate) fn inspect(bytes: &str) -> Result<SourceWorkspace, PreviewError> {
    if bytes.len() > MAX_SOURCE_BYTES {
        return Err(PreviewError::Limit);
    }
    let project: Project = serde_json::from_str(bytes).map_err(|_| PreviewError::InvalidSource)?;
    if project.version != 1 {
        return Err(PreviewError::InvalidSource);
    }
    if project.collections.len()
        + project.environments.len()
        + project
            .collections
            .iter()
            .map(|c| c.requests.len())
            .sum::<usize>()
        + project
            .environments
            .iter()
            .map(|e| e.values.len())
            .sum::<usize>()
        > MAX_ENTITIES
    {
        return Err(PreviewError::Limit);
    }
    let mut issues = Vec::new();
    let collections = project
        .collections
        .into_iter()
        .enumerate()
        .map(|(collection, source)| {
            let requests = source
                .requests
                .into_iter()
                .enumerate()
                .map(|(index, value)| {
                    let value = value.0;
                    let location = SourceLocation::Request { collection, index };
                    if !shape::valid_request(&value) {
                        issues.push(MigrationIssue::blocker(
                            location,
                            IssueCode::UnknownOrMalformedField,
                        ));
                        return None;
                    }
                    if value.get("response").is_some() {
                        issues.push(MigrationIssue::blocker(
                            location,
                            IssueCode::ArchivedResponse,
                        ));
                    }
                    if value["protocol"]["type"]
                        .as_str()
                        .is_some_and(|kind| kind.eq_ignore_ascii_case("websocket"))
                    {
                        issues.push(MigrationIssue::warning(
                            location,
                            IssueCode::WebSocketComposerStoredSeparately,
                        ));
                        if value["protocol"]["messages"]
                            .as_array()
                            .is_some_and(|rows| !rows.is_empty())
                        {
                            issues.push(MigrationIssue::blocker(
                                location,
                                IssueCode::ArchivedWebSocketMessages,
                            ));
                        }
                    }
                    let mut saved_input = value;
                    if let Some(object) = saved_input.as_object_mut() {
                        object.remove("response");
                    }
                    let converted = serde_json::from_value::<LegacyRequest>(saved_input)
                        .map_err(|_| IssueCode::UnknownOrMalformedField)
                        .and_then(|request| {
                            request.into_native().map_err(|error| match error {
                                LegacyMappingError::TemplateDependentMultipart => {
                                    IssueCode::TemplateDependentMultipart
                                }
                                LegacyMappingError::InvalidPolicy(_) => {
                                    IssueCode::InvalidRequestPolicy
                                }
                                LegacyMappingError::UnsupportedField(_) => {
                                    IssueCode::UnsupportedInput
                                }
                            })
                        });
                    let converted = match converted {
                        Ok(definition) => Some(definition),
                        Err(code) => {
                            issues.push(MigrationIssue::blocker(location, code));
                            return None;
                        }
                    };
                    let converted = converted
                        .filter(|definition| definition.validate_for_save().is_ok());
                    if converted.is_none() {
                        issues.push(MigrationIssue::blocker(
                            location,
                            IssueCode::UnsupportedInput,
                        ));
                    }
                    converted
                })
                .collect();
            SourceCollection {
                name: source.name,
                requests,
            }
        })
        .collect();
    let selected_environment =
        if project.environments.is_empty() && project.selected_environment == 0 {
            None
        } else {
            Some(project.selected_environment)
        };
    Ok(SourceWorkspace {
        name: "Imported workspace".into(),
        collections,
        environments: project
            .environments
            .into_iter()
            .map(|e| SourceEnvironment {
                name: e.name,
                entries: e.values,
            })
            .collect(),
        selected_environment,
        issues,
    })
}

fn unique_entries<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<(String, String)>, D::Error> {
    struct Entries;
    impl<'de> serde::de::Visitor<'de> for Entries {
        type Value = Vec<(String, String)>;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("an ordered object with unique environment keys")
        }
        fn visit_map<M: serde::de::MapAccess<'de>>(
            self,
            mut map: M,
        ) -> Result<Self::Value, M::Error> {
            let mut seen = HashSet::new();
            let mut rows = Vec::new();
            while let Some((key, value)) = map.next_entry::<String, String>()? {
                if !seen.insert(key.clone()) {
                    return Err(serde::de::Error::custom("duplicate environment key"));
                }
                rows.push((key, value));
            }
            Ok(rows)
        }
    }
    deserializer.deserialize_map(Entries)
}

/// Current serializer round trip catches missing/defaulted and unknown fields without duplicating DTOs.
pub(crate) fn decode_exact<T: serde::de::DeserializeOwned + serde::Serialize>(
    bytes: &str,
) -> Result<T, PreviewError> {
    let value: checked_json::CheckedValue =
        serde_json::from_str(bytes).map_err(|_| PreviewError::InvalidSource)?;
    let typed: T =
        serde_json::from_value(value.0.clone()).map_err(|_| PreviewError::InvalidSource)?;
    if serde_json::to_value(&typed).map_err(|_| PreviewError::InvalidSource)? != value.0 {
        return Err(PreviewError::InvalidSource);
    }
    Ok(typed)
}
