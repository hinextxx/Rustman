//! Offline selection retains effective path/root policy and all component definitions.
use crate::{ImportLimits, check_input, review};
use serde_json::Value;
use std::collections::HashSet;

pub const MAX_OPERATIONS: usize = 2048;
pub const MAX_SELECTED: usize = 256;
const METHODS: [&str; 8] = [
    "get", "put", "post", "delete", "options", "head", "patch", "trace",
];

#[derive(Clone)]
pub struct Operation {
    pub method: &'static str,
    pub path: String,
    pub name: String,
}

pub struct OpenApiCatalog {
    source: Value,
    operations: Vec<Operation>,
    referenced_paths: usize,
}
impl std::fmt::Debug for OpenApiCatalog {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OpenApiCatalog")
            .field("operations", &self.operations.len())
            .finish_non_exhaustive()
    }
}

#[derive(Clone)]
pub struct Inspection {
    pub diagnostics: Vec<review::Diagnostic>,
    pub template: Option<String>,
    pub preview_limited: bool,
}
impl std::fmt::Debug for Inspection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OperationInspection")
            .field("diagnostics", &self.diagnostics.len())
            .finish_non_exhaustive()
    }
}

impl OpenApiCatalog {
    pub fn parse(input: &str) -> Result<Self, &'static str> {
        check_input(input, ImportLimits::default()).map_err(|_| "Source exceeds 16 MiB")?;
        let source: Value = serde_yaml::from_str(input).map_err(|_| "Invalid OpenAPI JSON/YAML")?;
        if !source["openapi"]
            .as_str()
            .is_some_and(|v| v.starts_with("3.0."))
        {
            return Err("Only OpenAPI 3.0 operation templates are supported");
        }
        // Use the existing unchanged parser to validate shape; no resource resolver is installed.
        let _: openapiv3::OpenAPI =
            serde_yaml::from_str(input).map_err(|_| "Invalid OpenAPI document structure")?;
        let paths = source["paths"]
            .as_object()
            .ok_or("OpenAPI paths must be an object")?;
        if paths.len() > MAX_OPERATIONS {
            return Err("Catalog exceeds 2048 paths/operations; split the source");
        }
        let mut operations = Vec::new();
        let mut referenced_paths = 0;
        for (path, item) in paths {
            if !path.starts_with('/') || path.len() > 2048 || path.chars().any(char::is_control) {
                return Err(
                    "Operation paths must start with '/', contain no controls and fit 2048 bytes",
                );
            }
            if item.get("$ref").is_some() {
                referenced_paths += 1;
            }
            for method in METHODS {
                if let Some(operation) = item.get(method) {
                    if operations.len() == MAX_OPERATIONS {
                        return Err("Catalog exceeds 2048 operations; split the source");
                    }
                    let name = operation["summary"]
                        .as_str()
                        .or_else(|| operation["operationId"].as_str())
                        .unwrap_or("");
                    operations.push(Operation {
                        method,
                        path: path.clone(),
                        name: name.chars().filter(|c| !c.is_control()).take(256).collect(),
                    });
                }
            }
        }
        if operations.is_empty() {
            return Err(
                "No direct operations are available; referenced path items are not fetched or resolved",
            );
        }
        Ok(Self {
            source,
            operations,
            referenced_paths,
        })
    }
    pub fn operations(&self) -> &[Operation] {
        &self.operations
    }
    pub fn referenced_paths(&self) -> usize {
        self.referenced_paths
    }

    pub fn selection_source(&self, selected: &[usize]) -> Result<String, &'static str> {
        if selected.is_empty() || selected.len() > MAX_SELECTED {
            return Err("Select 1 to 256 operations");
        }
        let mut seen = HashSet::new();
        let mut chosen = HashSet::new();
        for index in selected {
            if !seen.insert(*index) {
                return Err("Duplicate operation selection");
            }
            let operation = self
                .operations
                .get(*index)
                .ok_or("Operation selection is unavailable")?;
            chosen.insert((operation.path.as_str(), operation.method));
        }
        let mut source = self.source.clone();
        let paths = source["paths"]
            .as_object_mut()
            .ok_or("Invalid retained source")?;
        paths.retain(|path, item| {
            let keep = chosen.iter().any(|(selected, _)| *selected == path);
            if keep {
                for method in METHODS {
                    if !chosen.contains(&(path.as_str(), method)) {
                        if let Some(item) = item.as_object_mut() {
                            item.remove(method);
                        }
                    }
                }
            }
            keep
        });
        // Path parameters/servers, root security and all components stay unchanged.
        // The normal strict review must still accept every selected operation.
        let encoded =
            serde_json::to_string(&source).map_err(|_| "Could not encode selected operations")?;
        check_input(&encoded, ImportLimits::default())
            .map_err(|_| "Selected source exceeds 16 MiB after encoding")?;
        Ok(encoded)
    }

    pub fn inspect(&self, index: usize) -> Result<Inspection, &'static str> {
        let source = self.selection_source(&[index])?;
        let reviewed = review::review(&source, review::Format::OpenApi, "", "");
        let mut preview_limited = false;
        let template = match reviewed.payload {
            Some(review::Payload::Collection(bundle)) => {
                let mut stack = vec![&bundle.root];
                let mut requests = Vec::new();
                while let Some(collection) = stack.pop() {
                    requests.extend(collection.requests.iter());
                    stack.extend(&collection.children);
                }
                if requests.len() != 1 {
                    return Err("Selected operation did not produce exactly one template");
                }
                let mut text = serde_json::to_string_pretty(requests[0])
                    .map_err(|_| "Could not inspect generated template")?;
                if text.len() > 8192 {
                    let mut end = 8192;
                    while !text.is_char_boundary(end) {
                        end -= 1;
                    }
                    text.truncate(end);
                    preview_limited = true;
                }
                Some(text)
            }
            _ => None,
        };
        Ok(Inspection {
            template,
            diagnostics: reviewed.diagnostics,
            preview_limited,
        })
    }
}
