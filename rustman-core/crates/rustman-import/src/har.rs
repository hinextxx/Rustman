//! A bounded HAR 1.2 request-definition adapter, not a wire capture or replay engine.
//! Entry response/timing metadata is deliberately not imported.
mod request;
use crate::{
    ImportBundle, ImportCollection, ImportLimits, check_input,
    openapi_catalog::{Inspection, MAX_OPERATIONS, MAX_SELECTED, Operation},
    review::{Payload, Review},
};
use serde::Deserialize;
use serde_json::Value;
use std::collections::HashSet;

#[derive(Deserialize)]
struct Document {
    log: Log,
}
#[derive(Deserialize)]
struct Log {
    version: String,
    entries: Vec<Entry>,
}
#[derive(Deserialize)]
struct Entry {
    request: Value,
}

pub struct HarCatalog {
    requests: Vec<Value>,
    entries: Vec<Operation>,
}
impl std::fmt::Debug for HarCatalog {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HarCatalog")
            .field("entries", &self.entries.len())
            .finish_non_exhaustive()
    }
}
impl HarCatalog {
    pub fn parse(input: &str) -> Result<Self, &'static str> {
        check_input(input, ImportLimits::default()).map_err(|_| "HAR source exceeds 16 MiB")?;
        let doc: Document = serde_json::from_str(input.trim_start_matches('\u{feff}'))
            .map_err(|_| "Invalid HAR JSON structure")?;
        if doc.log.version != "1.2" {
            return Err("Only the HAR 1.2 request subset is supported");
        }
        if doc.log.entries.is_empty() || doc.log.entries.len() > MAX_OPERATIONS {
            return Err("Choose a HAR with 1 to 2048 entries");
        }
        let requests: Vec<_> = doc.log.entries.into_iter().map(|e| e.request).collect();
        let entries = requests
            .iter()
            .enumerate()
            .map(|(index, value)| Operation {
                method: match value["method"].as_str() {
                    Some("GET") => "GET",
                    Some("POST") => "POST",
                    Some("PUT") => "PUT",
                    Some("PATCH") => "PATCH",
                    Some("DELETE") => "DELETE",
                    Some("HEAD") => "HEAD",
                    Some("OPTIONS") => "OPTIONS",
                    Some("TRACE") => "TRACE",
                    _ => "?",
                },
                // List metadata never reveals user info, fragments or query secrets.
                path: safe_endpoint(value["url"].as_str().unwrap_or_default()),
                name: format!("HAR request {}", index + 1),
            })
            .collect();
        Ok(Self { requests, entries })
    }
    pub fn entries(&self) -> &[Operation] {
        &self.entries
    }
    pub fn review(&self, selected: &[usize]) -> Review {
        let mut review = Review::new();
        let mut seen = HashSet::new();
        if selected.is_empty()
            || selected.len() > MAX_SELECTED
            || selected
                .iter()
                .any(|i| *i >= self.requests.len() || !seen.insert(*i))
        {
            review.error(
                "/selection",
                "Select 1 to 256 distinct available HAR entries.",
            );
            return review;
        }
        review.warn("/", "HAR imports saved request definitions only, not captured responses, timing, browser state or original wire bytes. Nothing is sent.");
        review.warn("/", "Selected URLs, headers, cookies and bodies may contain credentials. They are stored verbatim in the workspace; inspect before importing or sharing.");
        let mut root = ImportCollection::new("Imported HAR");
        for index in selected {
            match request::convert(
                self.requests[*index].clone(),
                format!("HAR request {}", index + 1),
            ) {
                Ok(value) => root.requests.push(value),
                Err(message) => review.error(format!("/log/entries/{index}/request"), message),
            }
        }
        if !review.blocked() {
            review.payload = Some(Payload::Collection(ImportBundle {
                root,
                warnings: Vec::new(),
            }));
        }
        review
    }
    pub fn inspect(&self, index: usize) -> Result<Inspection, &'static str> {
        if index >= self.requests.len() {
            return Err("HAR entry is unavailable");
        }
        let reviewed = self.review(&[index]);
        let mut preview_limited = false;
        let template = match reviewed.payload {
            Some(Payload::Collection(bundle)) => {
                let mut text = serde_json::to_string_pretty(&bundle.root.requests[0])
                    .map_err(|_| "Could not encode HAR request preview")?;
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
            diagnostics: reviewed.diagnostics,
            template,
            preview_limited,
        })
    }
}
fn safe_endpoint(value: &str) -> String {
    let Ok(mut url) = url::Url::parse(value) else {
        return "Invalid endpoint".into();
    };
    if !matches!(url.scheme(), "http" | "https") {
        return "Unsupported endpoint scheme".into();
    }
    let _ = url.set_username("");
    let _ = url.set_password(None);
    url.set_query(None);
    url.set_fragment(None);
    url.as_str().chars().take(512).collect()
}
