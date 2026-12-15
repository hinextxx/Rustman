//! Explicit, bounded, run-local values. No serialization or Debug can reveal values.
use super::{preflight::RequirementKind, RunPlan};
use crate::authentication::AuthenticationSession;
use rustman_domain::authentication::SessionAuthorization;
use serde::Deserialize;
use zeroize::Zeroize;
pub mod csv_dataset;

pub const MAX_INPUT_BYTES: usize = 256 * 1024;
pub const MAX_DATASET_ROWS: usize = 100;
#[derive(Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RuntimeInputs {
    pub variables: Vec<NamedInput>,
    pub api_keys: Vec<NamedInput>,
    pub dataset: Vec<DatasetRow>,
}
#[derive(Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DatasetRow {
    pub variables: Vec<NamedInput>,
}
impl std::fmt::Debug for DatasetRow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DatasetRow")
            .field("variables", &self.variables.len())
            .finish()
    }
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NamedInput {
    pub name: String,
    pub value: String,
}
impl Drop for NamedInput {
    fn drop(&mut self) {
        self.value.zeroize();
    }
}
impl std::fmt::Debug for NamedInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("NamedInput([redacted])")
    }
}
impl std::fmt::Debug for RuntimeInputs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RuntimeInputs")
            .field("variables", &self.variables.len())
            .field("api_keys", &self.api_keys.len())
            .field("dataset_rows", &self.dataset.len())
            .finish()
    }
}
impl RuntimeInputs {
    pub fn from_dataset_json(text: &str) -> Result<Self, String> {
        if text.len() > MAX_INPUT_BYTES {
            return Err("Dataset input exceeds 256 KiB".into());
        }
        let input = Self {
            dataset: if text.trim().is_empty() {
                vec![]
            } else {
                serde_json::from_str(text).map_err(|_| "Invalid dataset JSON array")?
            },
            ..Self::default()
        };
        input.validate()?;
        Ok(input)
    }
    pub fn parse(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() > MAX_INPUT_BYTES {
            return Err("Runtime input exceeds 256 KiB".into());
        }
        let input: Self =
            serde_json::from_slice(bytes).map_err(|_| "Invalid runtime input JSON")?;
        input.validate()?;
        Ok(input)
    }
    pub fn validate(&self) -> Result<(), String> {
        if self.variables.len() + self.api_keys.len() > 128
            || self.dataset.len() > MAX_DATASET_ROWS
            || self
                .dataset
                .iter()
                .any(|row| row.variables.is_empty() || row.variables.len() > 128)
        {
            return Err(
                "At most 128 inputs per row and 100 nonempty dataset rows are supported".into(),
            );
        }
        let mut total = 0;
        for values in [&self.variables, &self.api_keys]
            .into_iter()
            .chain(self.dataset.iter().map(|row| &row.variables))
        {
            let mut names = std::collections::HashSet::new();
            for v in values {
                if v.name.trim().is_empty()
                    || v.name.trim() != v.name
                    || v.name.chars().any(char::is_control)
                    || v.name.len() > 128
                    || !names.insert(&v.name)
                    || v.value.is_empty()
                    || v.value.len() > 16384
                {
                    return Err("Runtime inputs require unique names of 1-128 bytes and values of 1-16384 bytes".into());
                }
                total += v.name.len() + v.value.len();
            }
        }
        if total > 64 * 1024 {
            return Err("Runtime values exceed 64 KiB".into());
        }
        Ok(())
    }
}
impl RunPlan {
    pub(super) fn validate_dataset_scopes(&self) -> Result<(), String> {
        for row in &self.dataset {
            for value in &row.variables {
                let name = &value.name;
                if self.environment.as_ref().is_some_and(|e| {
                    e.value
                        .entries
                        .iter()
                        .any(|v| v.enabled && v.key.trim() == name)
                }) || self.fixtures.iter().any(|f| &f.variable == name)
                    || self.requests.iter().any(|r| {
                        r.definition
                            .variables
                            .iter()
                            .any(|v| v.enabled && v.key.trim() == name)
                            || r.rules.extractors.iter().any(|e| &e.variable == name)
                    })
                {
                    return Err("Dataset binding conflicts with static inputs, saved values, fixtures or extractors".into());
                }
            }
        }
        Ok(())
    }
    /// Validate all inputs on a private candidate before changing the captured plan.
    pub fn bind_inputs(
        &mut self,
        inputs: RuntimeInputs,
        parent: &AuthenticationSession,
        isolated: bool,
    ) -> Result<AuthenticationSession, String> {
        self.bind_inputs_with_bindings(inputs, parent, isolated, &[])
    }
    pub(super) fn bind_inputs_with_bindings(
        &mut self,
        inputs: RuntimeInputs,
        parent: &AuthenticationSession,
        isolated: bool,
        steps: &[super::scenario::ScenarioStep],
    ) -> Result<AuthenticationSession, String> {
        inputs.validate()?;
        if !self.dataset.is_empty() {
            return Err("Runtime inputs are already bound; capture a new plan".into());
        }
        if self.total().saturating_mul(inputs.dataset.len().max(1)) > super::MAX_STEPS {
            return Err("Dataset exceeds 1000 total request steps".into());
        }
        let needs = self.input_requirements_with_bindings(steps)?;
        for (values, kind) in [
            (&inputs.variables, RequirementKind::Variable),
            (&inputs.api_keys, RequirementKind::ApiKey),
        ]
        .into_iter()
        .chain(
            inputs
                .dataset
                .iter()
                .map(|row| (&row.variables, RequirementKind::Variable)),
        ) {
            for v in values {
                if !needs
                    .iter()
                    .any(|r| r.kind == kind && r.binding.as_deref() == Some(v.name.as_str()))
                {
                    return Err(
                        "Unknown runtime input name; use this profile's preflight requirements"
                            .into(),
                    );
                }
            }
        }
        self.api_key_configs()?;
        let session = parent.fork_for_run().map_err(str::to_owned)?;
        for v in &inputs.api_keys {
            let need = needs
                .iter()
                .find(|r| {
                    r.kind == RequirementKind::ApiKey
                        && r.binding.as_deref() == Some(v.name.as_str())
                })
                .expect("validated binding");
            let Some(SessionAuthorization::ApiKey(config)) = self.requests[need.step - 1]
                .definition
                .protocol
                .session_authorization()
            else {
                return Err("Invalid API key configuration".into());
            };
            session
                .set_api_key(config, v.value.clone())
                .map_err(str::to_owned)?;
        }
        let mut candidate = self.clone();
        let values = inputs
            .variables
            .iter()
            .map(|v| (v.name.clone(), v.value.clone()))
            .collect();
        super::rules::merge_extracted(
            &mut candidate.environment,
            candidate.workspace,
            values,
            &mut Default::default(),
        )
        .map_err(|_| "Runtime variable limit exceeded")?;
        candidate.dataset = inputs.dataset;
        candidate.check_inputs_with_bindings(&session, isolated, steps)?;
        *self = candidate;
        Ok(session)
    }
}
