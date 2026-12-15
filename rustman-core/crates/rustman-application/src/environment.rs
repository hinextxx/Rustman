//! Captured execution inputs. Clocks, UUID generation, and selected UI rows belong to the host.

use regex::Regex;
use std::collections::HashMap;
use std::sync::LazyLock;

pub mod editor;
pub mod exchange;
pub mod inspection;

static PLACEHOLDER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\{\{([^{}]+)\}\}|<<([^<>]+)>>").expect("static placeholder expression")
});

#[derive(Clone)]
pub struct DynamicValues {
    pub now: String,
    pub timestamp: String,
    pub uuid_v4: String,
    pub uuid_v7: String,
}

#[derive(Clone, Copy)]
pub struct TemplateLimits {
    pub depth: usize,
    pub output_bytes: usize,
    pub substitutions: usize,
}

impl Default for TemplateLimits {
    fn default() -> Self {
        Self {
            depth: 16,
            output_bytes: 1024 * 1024,
            substitutions: 4096,
        }
    }
}

/// Variables are supplied in precedence order, highest first. Values are never logged by Debug.
#[derive(Clone)]
pub struct TemplateContext {
    values: HashMap<String, String>,
    limits: TemplateLimits,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TemplateError {
    #[error("Unresolved environment variable: {0}")]
    Unresolved(String),
    #[error("Recursive environment reference: {0}")]
    Recursive(String),
    #[error("Environment template exceeds the expansion limit")]
    ExpansionLimit,
}

impl TemplateContext {
    /// Effective names only; editor catalogs must not expose resolved values.
    pub fn variable_names(&self) -> impl Iterator<Item = &str> {
        self.values.keys().map(String::as_str)
    }

    pub fn capture<'a>(
        variables: impl IntoIterator<Item = (&'a str, &'a str)>,
        dynamic: DynamicValues,
    ) -> Self {
        let mut values = HashMap::new();
        for (key, value) in variables {
            let key = key.trim();
            if !key.is_empty() {
                values
                    .entry(key.to_owned())
                    .or_insert_with(|| value.to_owned());
            }
        }
        for (key, value) in [
            ("NOW", dynamic.now),
            ("TIMESTAMP", dynamic.timestamp),
            ("UUIDv4", dynamic.uuid_v4),
            ("UUIDv7", dynamic.uuid_v7),
        ] {
            values.entry(key.into()).or_insert(value);
        }
        Self {
            values,
            limits: TemplateLimits::default(),
        }
    }

    pub fn with_limits(mut self, limits: TemplateLimits) -> Self {
        self.limits = limits;
        self
    }

    /// Adds a higher-precedence scope while preserving first-enabled-row-wins semantics.
    pub fn with_precedence<'a>(
        mut self,
        variables: impl IntoIterator<Item = (&'a str, &'a str)>,
    ) -> Self {
        let mut values = HashMap::new();
        for (key, value) in variables {
            let key = key.trim();
            if !key.is_empty() {
                values
                    .entry(key.to_owned())
                    .or_insert_with(|| value.to_owned());
            }
        }
        for (key, value) in self.values {
            values.entry(key).or_insert(value);
        }
        self.values = values;
        self
    }

    pub fn resolve(&self, input: &str) -> Result<String, TemplateError> {
        self.expand(input, &mut Vec::new(), &mut 0, false)
    }

    /// Used by editor previews and legacy imports that resolve remaining scopes later.
    pub fn resolve_partial(&self, input: &str) -> Result<String, TemplateError> {
        self.expand(input, &mut Vec::new(), &mut 0, true)
    }

    /// Inspect unresolved declarative dependencies without evaluating scripts.
    pub fn unresolved_variables(&self, input: &str) -> Result<Vec<String>, TemplateError> {
        let partial = self.resolve_partial(input)?;
        let mut names = std::collections::BTreeSet::new();
        for captures in PLACEHOLDER.captures_iter(&partial) {
            let name = captures.get(1).or_else(|| captures.get(2)).expect("placeholder key").as_str().trim();
            names.insert(name.to_owned());
        }
        Ok(names.into_iter().collect())
    }

    fn expand(
        &self,
        input: &str,
        stack: &mut Vec<String>,
        count: &mut usize,
        partial: bool,
    ) -> Result<String, TemplateError> {
        if stack.len() > self.limits.depth || input.len() > self.limits.output_bytes {
            return Err(TemplateError::ExpansionLimit);
        }
        let mut output = String::new();
        let mut offset = 0;
        for captures in PLACEHOLDER.captures_iter(input) {
            *count += 1;
            if *count > self.limits.substitutions {
                return Err(TemplateError::ExpansionLimit);
            }
            let matched = captures.get(0).expect("full match");
            self.append(&mut output, &input[offset..matched.start()])?;
            let key = captures
                .get(1)
                .or_else(|| captures.get(2))
                .expect("placeholder key")
                .as_str()
                .trim();
            if let Some(value) = self.values.get(key) {
                if stack.iter().any(|active| active == key) {
                    return Err(TemplateError::Recursive(key.into()));
                }
                stack.push(key.into());
                let replacement = self.expand(value, stack, count, partial)?;
                stack.pop();
                self.append(&mut output, &replacement)?;
            } else if partial {
                self.append(&mut output, matched.as_str())?;
            } else {
                return Err(TemplateError::Unresolved(key.into()));
            }
            offset = matched.end();
        }
        self.append(&mut output, &input[offset..])?;
        Ok(output)
    }

    fn append(&self, output: &mut String, part: &str) -> Result<(), TemplateError> {
        if part.len() > self.limits.output_bytes.saturating_sub(output.len()) {
            return Err(TemplateError::ExpansionLimit);
        }
        output.push_str(part);
        Ok(())
    }
}
