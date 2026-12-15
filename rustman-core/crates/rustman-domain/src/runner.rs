//! Persisted finite workflow configuration. No response or credential values.
use crate::{CollectionId, EnvironmentId, RequestId, RunProfileId};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RunOptions {
    pub iterations: u16,
    pub delay_ms: u64,
    pub timeout_ms: u64,
    pub stop_on_failure: bool,
}
impl Default for RunOptions {
    fn default() -> Self {
        Self {
            iterations: 1,
            delay_ms: 0,
            timeout_ms: 30000,
            stop_on_failure: true,
        }
    }
}
impl RunOptions {
    pub fn validate(&self, count: usize) -> Result<(), String> {
        if count == 0
            || count > 100
            || self.iterations == 0
            || self.iterations > 100
            || count * usize::from(self.iterations) > 1000
            || self.delay_ms > 60000
            || !(100..=300000).contains(&self.timeout_ms)
        {
            return Err("Choose 1-100 supported requests, 1-100 iterations, at most 1000 steps, delay 0-60000 ms and timeout 100-300000 ms".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RunProfile {
    #[serde(default)]
    pub fixtures: Vec<WorkflowFixture>,
    pub id: RunProfileId,
    pub name: String,
    pub collection: CollectionId,
    pub request_ids: Vec<RequestId>,
    pub environment: Option<EnvironmentId>,
    pub options: RunOptions,
    #[serde(default)]
    pub rules: Vec<crate::runner_rules::RequestRules>,
}
impl RunProfile {
    pub fn validate(&self) -> Result<(), String> {
        validate_fixtures(&self.fixtures)?;
        crate::catalog::validate_name(&self.name).map_err(|_| "Invalid run profile name")?;
        self.options.validate(self.request_ids.len())?;
        let mut seen = std::collections::HashSet::new();
        if self.request_ids.iter().any(|id| !seen.insert(*id)) {
            return Err("Duplicate profile request".into());
        }
        let mut rule_ids = std::collections::HashSet::new();
        for entry in &self.rules {
            if !self.request_ids.contains(&entry.request_id) || !rule_ids.insert(entry.request_id) {
                return Err("Rules must reference unique selected requests".into());
            }
            entry.rules.validate()?;
        }
        if serde_json::to_vec(&self.rules)
            .map_err(|_| "Invalid profile rules")?
            .len()
            > 512 * 1024
        {
            return Err("Profile rules exceed 512 KiB".into());
        }
        Ok(())
    }
}

/// Portable, file-free fixtures. Bind addresses and runtime values are never saved.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum FixtureKind {
    Http,
    Graphql,
    Grpc,
    Websocket,
}
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct WorkflowFixture {
    pub kind: FixtureKind,
    pub variable: String,
    /// Inert, bounded input; the application validates it against the simulator API.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub configuration: Option<serde_json::Value>,
}
impl std::fmt::Debug for WorkflowFixture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WorkflowFixture")
            .field("kind", &self.kind)
            .field("variable", &self.variable)
            .field("configured", &self.configuration.is_some())
            .finish()
    }
}
pub fn validate_fixtures(fixtures: &[WorkflowFixture]) -> Result<(), String> {
    if fixtures.len() > 4 {
        return Err("At most four workflow fixtures are supported".into());
    }
    if serde_json::to_vec(fixtures)
        .map_err(|_| "Invalid fixture configuration")?
        .len()
        > 256 * 1024
    {
        return Err("Combined fixture definitions exceed 256 KiB".into());
    }
    let mut kinds = std::collections::HashSet::new();
    let mut names = std::collections::HashSet::new();
    for f in fixtures {
        if !kinds.insert(f.kind)
            || !names.insert(&f.variable)
            || f.variable.is_empty()
            || f.variable.len() > 128
            || !f
                .variable
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'_')
            || f.variable.as_bytes()[0].is_ascii_digit()
            || ["NOW", "TIMESTAMP", "UUIDv4", "UUIDv7"].contains(&f.variable.as_str())
        {
            return Err("Fixtures need unique protocols and ASCII variable identifiers (1-128 bytes, no reserved names)".into());
        }
    }
    Ok(())
}
