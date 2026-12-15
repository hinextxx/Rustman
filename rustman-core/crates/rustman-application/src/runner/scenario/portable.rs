//! Bounded portable inputs reuse exchange policy and the same scenario capture.
use super::*;
use crate::exchange::{
    invalid, CredentialPolicy, ExchangeCollection, ExchangeDocument, ExchangeEntry,
    ExchangeEnvironment, ExchangeRequest, MAX_EXCHANGE_BYTES,
};
use rustman_domain::catalog::{Environment, EnvironmentEntry};
use std::collections::HashMap;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Packet {
    format: String,
    version: u32,
    profile: ScenarioProfile,
    references: Vec<RequestId>,
    data: ExchangeDocument,
    excluded_authentication: bool,
}

#[derive(Serialize)]
pub struct Inspection {
    pub name: String,
    pub steps: usize,
    pub industrial_write: bool,
    pub excluded_authentication: bool,
    pub requirements: Vec<super::super::preflight::InputRequirement>,
    pub warning: &'static str,
}

impl DesktopWorkspace {
    /// Fresh identities and one optimistic transaction; preview never executes steps.
    pub async fn preview_scenario_import(
        &self, text: &str, grpc: Option<&crate::grpc::GrpcService>,
    ) -> Result<crate::exchange::ExchangePlan, StorageError> {
        let inspection = inspect(text, grpc)?;
        if inspection.excluded_authentication {
            return Err(invalid("Scenario authentication was excluded; reconfigure it in the source before importing. Import will not silently downgrade authentication."));
        }
        let packet = Packet::parse(text)?;
        let collection = packet.data.collections[0].id;
        let mut plan = self.preview_collection_import(&packet.data.encode()?, crate::exchange::ConflictPolicy::ImportAsCopies).await?;
        let mut profile = packet.profile;
        profile.id = RunProfileId::new();
        profile.collection = *plan.imported.collections.get(&collection).ok_or_else(||invalid("Missing imported collection"))?;
        profile.environment = plan.imported.environments.first().copied();
        let references: HashMap<_,_> = packet.references.into_iter().zip(plan.imported.requests.iter().copied()).collect();
        for step in &mut profile.steps {
            step.id = rustman_domain::StepId::new();
            if let ScenarioSource::SavedRequest(id) = &mut step.source {
                *id = *references.get(id).ok_or_else(||invalid("Missing imported request"))?;
            }
        }
        profile.validate().map_err(|error|invalid(&error))?;
        plan.mutations.push(self.scenario_repository().append_mutation(profile).await?);
        if plan.mutations.len() > crate::exchange::MAX_EXCHANGE_MUTATIONS || plan.mutations.iter()
            .map(|m|m.value.as_ref().map_or(0,String::len)).sum::<usize>() > 4 * 1024 * 1024 {
            return Err(invalid("Scenario import exceeds the atomic transaction budget"));
        }
        plan.preview.profiles = 1;
        plan.preview.requirements = inspection.requirements.iter().map(|r|r.description()).collect();
        if inspection.industrial_write { plan.preview.requirements.push("Contains industrial writes; importing grants no execution permission".into()); }
        Ok(plan)
    }

    /// Exports saved inputs, never runtime secrets, reports or a write grant.
    pub async fn export_scenario_bundle(
        &self,
        id: RunProfileId,
        grpc: Option<&crate::grpc::GrpcService>,
    ) -> Result<String, StorageError> {
        let mut profile = self
            .scenario_repository()
            .list()
            .await?
            .profiles
            .into_iter()
            .find(|p| p.id == id)
            .ok_or_else(|| invalid("Scenario no longer exists"))?;
        self.capture_scenario(profile.clone(), grpc).await?;
        let mut seen = HashSet::new();
        let references: Vec<_> = profile
            .steps
            .iter()
            .filter_map(ScenarioStep::saved_request)
            .filter(|id| seen.insert(*id))
            .collect();
        let plan = self
            .capture_run_mode(
                profile.collection,
                &references,
                profile.environment,
                profile.options.clone(),
                grpc,
                true,
            )
            .await?;
        let mut data = ExchangeDocument {
            format: "rustman-collections".into(),
            version: 1,
            credentials_included: false,
            collections: vec![ExchangeCollection {
                id: 0,
                parent: None,
                name: profile.name.clone(),
            }],
            requests: plan
                .requests
                .into_iter()
                .map(|r| ExchangeRequest {
                    collection: Some(0),
                    definition: r.definition,
                })
                .collect(),
            environments: plan
                .environment
                .into_iter()
                .map(|e| ExchangeEnvironment {
                    name: e.value.name,
                    entries: e
                        .value
                        .entries
                        .into_iter()
                        .map(|r| ExchangeEntry {
                            key: r.key,
                            value: r.value,
                            enabled: r.enabled,
                        })
                        .collect(),
                })
                .collect(),
        };
        let excluded_authentication = data
            .requests
            .iter()
            .any(|r| excluded_authentication(&r.definition));
        data.apply_policy(CredentialPolicy::Exclude);
        data.invalidate_local_tls();
        for (index, step) in profile.steps.iter_mut().enumerate() {
            if let ScenarioSource::OpcUa(input) = &mut step.source {
                use rustman_domain::request::industrial::OpcUaSecurityMode;
                if input.security.mode != OpcUaSecurityMode::None {
                    input.security.pki_dir = format!("{{{{OPCUA_{}_PKI}}}}", index + 1);
                    input.security.certificate_path = format!("{{{{OPCUA_{}_CERTIFICATE}}}}", index + 1);
                    input.security.private_key_path = format!("{{{{OPCUA_{}_PRIVATE_KEY}}}}", index + 1);
                }
            }
        }
        let packet = Packet {
            format: "rustman-scenario".into(),
            version: 1,
            profile,
            references,
            data,
            excluded_authentication,
        };
        let text =
            serde_json::to_string_pretty(&packet).map_err(|_| StorageError::InvalidDocument)?;
        inspect(&text, grpc)?;
        Ok(text)
    }
}

impl Packet {
    fn parse(text: &str) -> Result<Self, StorageError> {
        if text.len() > MAX_EXCHANGE_BYTES {
            return Err(invalid("Scenario bundle exceeds 2 MiB"));
        }
        let mut packet: Self =
            serde_json::from_str(text).map_err(|_| invalid("Invalid scenario bundle"))?;
        if packet.format != "rustman-scenario"
            || packet.version != 1
            || packet.data.credentials_included
        {
            return Err(invalid("Unsupported scenario format or credential policy"));
        }
        packet.profile.validate().map_err(|e| invalid(&e))?;
        packet.data.validate()?;
        let refs: HashSet<_> = packet.references.iter().copied().collect();
        let used: HashSet<_> = packet
            .profile
            .steps
            .iter()
            .filter_map(ScenarioStep::saved_request)
            .collect();
        if refs.len() != packet.references.len()
            || refs != used
            || refs.len() != packet.data.requests.len()
            || packet.data.environments.len() != usize::from(packet.profile.environment.is_some())
            || packet.data.collections.len() != 1
        {
            return Err(invalid("Invalid scenario input references"));
        }
        packet.excluded_authentication |= packet
            .data
            .requests
            .iter()
            .any(|r| excluded_authentication(&r.definition));
        packet.data.apply_policy(CredentialPolicy::Exclude);
        packet.data.invalidate_local_tls();
        Ok(packet)
    }
    fn capture(
        self,
        grpc: Option<&crate::grpc::GrpcService>,
    ) -> Result<CapturedScenario, StorageError> {
        let workspace = WorkspaceId::new();
        let plan = RunPlan {
            dataset: vec![],
            fixtures: vec![],
            workspace,
            collection: self.profile.collection,
            name: self.profile.name.clone(),
            options: self.profile.options.clone(),
            requests: self
                .data
                .requests
                .into_iter()
                .zip(self.references)
                .map(|(r, id)| RunRequest {
                    id,
                    definition: r.definition,
                    rules: Default::default(),
                })
                .collect(),
            environment: self.data.environments.into_iter().next().map(|e| {
                crate::catalog::Versioned {
                    revision: crate::records::RecordRevision::try_from(1)
                        .expect("initial revision"),
                    value: Environment {
                        id: self.profile.environment.expect("validated environment"),
                        workspace_id: workspace,
                        name: e.name,
                        entries: e
                            .entries
                            .into_iter()
                            .map(|r| EnvironmentEntry {
                                id: rustman_domain::EnvironmentEntryId::new(),
                                key: r.key,
                                value: r.value,
                                enabled: r.enabled,
                            })
                            .collect(),
                    },
                }
            }),
        };
        CapturedScenario::from_plan(self.profile, plan, grpc)
    }
}

/// Local validation only; no storage, scripts, transport or authentication is opened.
pub fn inspect(
    text: &str,
    grpc: Option<&crate::grpc::GrpcService>,
) -> Result<Inspection, StorageError> {
    let packet = Packet::parse(text)?;
    let excluded_authentication = packet.excluded_authentication;
    let captured = packet.capture(grpc)?;
    Ok(Inspection {
        name: captured.profile.name.clone(),
        steps: captured.profile.steps.len(),
        industrial_write: captured
            .profile
            .steps
            .iter()
            .any(|s| matches!(s.action, StepAction::ModbusWriteReadback { .. })),
        excluded_authentication,
        requirements: captured
            .input_requirements()
            .map_err(|e| invalid(&e))?,
        warning: crate::exchange::EXCHANGE_WARNING,
    })
}

pub fn capture(
    text: &str,
    grpc: Option<&crate::grpc::GrpcService>,
) -> Result<CapturedScenario, StorageError> {
    let packet = Packet::parse(text)?;
    if packet.excluded_authentication {
        return Err(invalid(
            "Excluded authentication must be reconfigured before execution",
        ));
    }
    packet.capture(grpc)
}

fn excluded_authentication(request: &rustman_domain::request::RequestDefinition) -> bool {
    use rustman_domain::request::{HeaderAuthKind, ProtocolDefinition, SocketIoAuthKind};
    if crate::workflow_bundle::has_saved_authentication(request) {
        return true;
    }
    match &request.protocol {
        ProtocolDefinition::Graphql(input) => !input.connection_init.is_empty(),
        ProtocolDefinition::SocketIo(input) => {
            !input.namespace_auth.is_empty()
                || (input.auth_enabled && input.auth_kind != SocketIoAuthKind::None)
        }
        ProtocolDefinition::Sse(input) => {
            (input.options.auth.enabled && input.options.auth.kind != HeaderAuthKind::None)
                || input.options.headers.iter().any(|h| {
                    matches!(
                        h.key.trim().to_ascii_lowercase().as_str(),
                        "authorization"
                            | "proxy-authorization"
                            | "cookie"
                            | "x-api-key"
                            | "api-key"
                    )
                })
        }
        _ => false,
    }
}
