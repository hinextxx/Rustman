//! Bounded portable workflows reuse collection exchange, not database backups.
use crate::{
    documents::StorageError,
    exchange::{invalid, ExchangeDocument, MAX_EXCHANGE_BYTES},
};
use rustman_domain::{runner::RunOptions, runner_rules::StepRules};
use serde::{Deserialize, Serialize};
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Bundle {
    pub format: String,
    pub version: u32,
    pub data: ExchangeDocument,
    pub profiles: Vec<Profile>,
    #[serde(default)]
    pub excluded_authentication: Vec<u32>,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Profile {
    #[serde(default)]
    pub fixtures: Vec<rustman_domain::runner::WorkflowFixture>,
    pub name: String,
    pub collection: u32,
    pub requests: Vec<u32>,
    pub environment: Option<u32>,
    pub options: RunOptions,
    pub rules: Vec<Rules>,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Rules {
    pub request: u32,
    pub rules: StepRules,
}
#[derive(Debug, Serialize)]
pub struct FixtureInspection {
    pub kind: rustman_domain::runner::FixtureKind,
    pub variable: String,
    pub configured: bool,
}
#[derive(Debug, Serialize)]
pub struct BundleInspection {
    pub fixtures: Vec<Vec<FixtureInspection>>,
    pub profile_inputs: Vec<Vec<crate::runner::preflight::InputRequirement>>,
    pub profiles: Vec<String>,
    pub requirements: Vec<String>,
}
pub fn inspect(input: &str) -> Result<BundleInspection, StorageError> {
    let bundle = Bundle::parse(input)?;
    Ok(BundleInspection {
        fixtures: bundle
            .profiles
            .iter()
            .map(|p| {
                p.fixtures
                    .iter()
                    .map(|f| FixtureInspection {
                        kind: f.kind,
                        variable: f.variable.clone(),
                        configured: f.configuration.is_some(),
                    })
                    .collect()
            })
            .collect(),
        profile_inputs: (0..bundle.profiles.len())
            .map(|i| bundle.profile_requirements(i))
            .collect::<Result<_, _>>()?,
        profiles: bundle.profiles.iter().map(|p| p.name.clone()).collect(),
        requirements: bundle.requirements(),
    })
}
/// Zero-based profile selection; no database, files or network are accessed.
pub fn inspect_profile(
    input: &str,
    index: usize,
) -> Result<Vec<crate::runner::preflight::InputRequirement>, StorageError> {
    Bundle::parse(input)?.profile_requirements(index)
}
impl Bundle {
    pub(crate) fn parse(input: &str) -> Result<Self, StorageError> {
        if input.len() > MAX_EXCHANGE_BYTES {
            return Err(invalid("Workflow bundle exceeds 2 MiB"));
        }
        let mut bundle: Self =
            serde_json::from_str(input).map_err(|_| invalid("Invalid workflow bundle JSON"))?;
        if bundle.format != "rustman-workflow"
            || ![1, 2].contains(&bundle.version)
            || bundle.profiles.is_empty()
            || bundle.profiles.len() > 64
        {
            return Err(invalid("Unsupported workflow bundle or profile count"));
        }
        bundle.data.validate()?;
        if bundle.excluded_authentication.len() > bundle.data.requests.len()
            || bundle
                .excluded_authentication
                .iter()
                .any(|i| *i as usize >= bundle.data.requests.len())
        {
            return Err(invalid("Invalid excluded authentication reference"));
        }
        // A file claiming exclusion may still contain credentials; enforce the policy.
        if !bundle.data.credentials_included {
            for (i, request) in bundle.data.requests.iter().enumerate() {
                if has_saved_authentication(&request.definition)
                    && !bundle.excluded_authentication.contains(&(i as u32))
                {
                    bundle.excluded_authentication.push(i as u32);
                }
            }
        }
        if !bundle.data.credentials_included {
            bundle
                .data
                .apply_policy(crate::exchange::CredentialPolicy::Exclude);
        }
        for profile in &bundle.profiles {
            if bundle.version == 1 && profile.fixtures.iter().any(|f| f.configuration.is_some()) {
                return Err(invalid(
                    "Custom fixture configuration requires workflow version 2",
                ));
            }
            crate::runner::fixtures::validate_fixtures(&profile.fixtures)
                .map_err(|e| invalid(&e))?;
            rustman_domain::catalog::validate_name(&profile.name).map_err(invalid)?;
            profile
                .options
                .validate(profile.requests.len())
                .map_err(|e| invalid(&e))?;
            if profile.requests.is_empty()
                || profile.requests.len() > 100
                || profile.requests.len() * usize::from(profile.options.iterations) > 1000
            {
                return Err(invalid("Workflow step limit exceeded"));
            }
            if !bundle
                .data
                .collections
                .iter()
                .any(|c| c.id == profile.collection)
                || profile
                    .environment
                    .is_some_and(|i| i as usize >= bundle.data.environments.len())
            {
                return Err(invalid(
                    "Workflow references missing collection or environment",
                ));
            }
            let mut seen = std::collections::HashSet::new();
            for index in &profile.requests {
                let request = bundle
                    .data
                    .requests
                    .get(*index as usize)
                    .ok_or_else(|| invalid("Missing workflow request"))?;
                if !seen.insert(index) {
                    return Err(invalid("Duplicate workflow request"));
                }
                let mut parent = request.collection;
                while parent.is_some() && parent != Some(profile.collection) {
                    parent = bundle
                        .data
                        .collections
                        .iter()
                        .find(|c| Some(c.id) == parent)
                        .and_then(|c| c.parent);
                }
                if parent.is_none() {
                    return Err(invalid("Workflow request is outside its collection"));
                }
            }
            let mut seen = std::collections::HashSet::new();
            for rule in &profile.rules {
                if !profile.requests.contains(&rule.request) || !seen.insert(rule.request) {
                    return Err(invalid("Invalid workflow rule reference"));
                }
                crate::runner::validate_request_rules(
                    &bundle.data.requests[rule.request as usize].definition,
                    &rule.rules,
                )
                .map_err(|e| invalid(&e))?;
            }
        }
        for index in 0..bundle.profiles.len() {
            bundle.profile_requirements(index)?;
        }
        Ok(bundle)
    }
    pub(crate) fn encode(&self) -> Result<String, StorageError> {
        let text = serde_json::to_string_pretty(self)
            .map_err(|_| invalid("Could not encode workflow bundle"))?;
        Self::parse(&text)?;
        Ok(text)
    }
    pub(crate) fn requirements(&self) -> Vec<String> {
        self.profiles
            .iter()
            .enumerate()
            .flat_map(|(i, _)| {
                self.profile_requirements(i)
                    .map(|r| {
                        r.into_iter()
                            .map(|r| format!("Profile {}: {}", i + 1, r.description()))
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_else(|e| vec![e.to_string()])
            })
            .collect()
    }
    fn profile_requirements(
        &self,
        index: usize,
    ) -> Result<Vec<crate::runner::preflight::InputRequirement>, StorageError> {
        use crate::runner::{
            preflight::{InputRequirement, RequirementKind},
            RunPlan, RunRequest,
        };
        use rustman_domain::{
            catalog::{Environment, EnvironmentEntry},
            CollectionId, EnvironmentEntryId, EnvironmentId, RequestId, WorkspaceId,
        };
        let profile = self
            .profiles
            .get(index)
            .ok_or_else(|| invalid("Profile number is outside this bundle"))?;
        let workspace = WorkspaceId::new();
        let mut plan = RunPlan {
            dataset: vec![],
            fixtures: vec![],
            workspace,
            collection: CollectionId::new(),
            name: profile.name.clone(),
            options: profile.options.clone(),
            requests: profile
                .requests
                .iter()
                .map(|i| RunRequest {
                    id: RequestId::new(),
                    definition: self.data.requests[*i as usize].definition.clone(),
                    rules: profile
                        .rules
                        .iter()
                        .find(|r| r.request == *i)
                        .map(|r| r.rules.clone())
                        .unwrap_or_default(),
                })
                .collect(),
            environment: profile.environment.map(|i| crate::catalog::Versioned {
                revision: crate::records::RecordRevision::try_from(1).unwrap(),
                value: Environment {
                    id: EnvironmentId::new(),
                    workspace_id: workspace,
                    name: "Inspection".into(),
                    entries: self.data.environments[i as usize]
                        .entries
                        .iter()
                        .map(|e| EnvironmentEntry {
                            id: EnvironmentEntryId::new(),
                            key: e.key.clone(),
                            value: e.value.clone(),
                            enabled: e.enabled,
                        })
                        .collect(),
                },
            }),
        };
        plan.set_fixtures(profile.fixtures.clone())
            .map_err(|e| invalid(&e))?;
        let mut needs = plan.input_requirements().map_err(|e| invalid(&e))?;
        for (step, index) in profile.requests.iter().enumerate() {
            if self.excluded_authentication.contains(index) {
                needs.push(InputRequirement {
                    step: step + 1,
                    field: "excluded authentication".into(),
                    kind: RequirementKind::ExcludedAuthentication,
                    binding: None,
                    required: true,
                });
            }
        }
        Ok(needs)
    }
}

pub(crate) fn has_saved_authentication(r: &rustman_domain::request::RequestDefinition) -> bool {
    use rustman_domain::request::{Authorization, HeaderAuthKind, ProtocolDefinition};
    let (auth, headers) = match &r.protocol {
        ProtocolDefinition::Http(h) => (
            !matches!(
                h.auth,
                Authorization::None | Authorization::ApiKey(_) | Authorization::OAuth(_)
            ),
            &h.headers,
        ),
        ProtocolDefinition::Graphql(g) => (
            g.auth.enabled && g.auth.kind != HeaderAuthKind::None,
            &g.headers,
        ),
        ProtocolDefinition::Websocket(w) => (
            !matches!(
                w.auth,
                Authorization::None | Authorization::ApiKey(_) | Authorization::OAuth(_)
            ),
            &w.headers,
        ),
        ProtocolDefinition::Grpc(g) => (false, &g.metadata),
        ProtocolDefinition::Mqtt(m) => return !m.username.is_empty() || m.password.value() != Some(""),
        _ => return false,
    };
    auth || headers.iter().any(|h| {
        matches!(
            h.key.trim().to_ascii_lowercase().as_str(),
            "authorization" | "proxy-authorization" | "cookie" | "x-api-key" | "api-key"
        )
    })
}
