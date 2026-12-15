use std::collections::HashSet;

use serde::Deserialize;

use crate::{
    check_input, import_name, value_text, ImportEnvironment, ImportEnvironmentEntry, ImportError,
    ImportLimits,
};

#[derive(Deserialize)]
struct PostmanEnvironment {
    name: String,
    #[serde(default)]
    values: Vec<PostmanEnvironmentValue>,
}

#[derive(Deserialize)]
struct PostmanEnvironmentValue {
    key: String,
    value: serde_json::Value,
    #[serde(default = "enabled_by_default")]
    enabled: bool,
}

const fn enabled_by_default() -> bool {
    true
}

pub fn parse_postman_environment(
    input: &str,
    force_uppercase_keys: bool,
    use_disabled: bool,
    limits: ImportLimits,
) -> Result<ImportEnvironment, ImportError> {
    check_input(input, limits)?;
    let source: PostmanEnvironment = serde_json::from_str(input)
        .or_else(|_| serde_yaml::from_str(input))
        .map_err(|error| ImportError::Invalid(error.to_string()))?;
    let mut entries = Vec::new();
    let mut keys = HashSet::new();
    let mut warnings = Vec::new();
    for source in source.values {
        if !source.enabled && !use_disabled {
            continue;
        }
        let key = if force_uppercase_keys {
            source.key.trim().to_ascii_uppercase()
        } else {
            source.key.trim().to_string()
        };
        if key.is_empty() || key.len() > 512 {
            warnings.push("Skipped an environment entry with an invalid key".into());
            continue;
        }
        if !keys.insert(key.clone()) {
            warnings.push(format!("Skipped duplicate environment key {key}"));
            continue;
        }
        entries.push(ImportEnvironmentEntry {
            key,
            value: value_text(&source.value),
            enabled: source.enabled,
        });
        if entries.len() > limits.max_entities.min(1024) {
            return Err(ImportError::EntityLimitExceeded);
        }
    }
    Ok(ImportEnvironment {
        name: import_name(&source.name, "Imported Environment"),
        entries,
        warnings,
    })
}
