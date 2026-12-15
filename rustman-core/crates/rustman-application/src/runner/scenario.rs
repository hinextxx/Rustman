//! Scenario policy lowers authored steps into the existing finite execution loop.
use super::*;
use crate::{desktop_workspace::DesktopWorkspace, documents::StorageError};
use rustman_domain::request::{InputRow, ProtocolDefinition};
use rustman_domain::runner_rules::Assertion;
use rustman_domain::scenario::{
    reserved_variable, CORRELATION_VARIABLE, STEP_CORRELATION_VARIABLE,
};
pub use rustman_domain::scenario::{
    BindingSource, ScenarioProfile, ScenarioSource, ScenarioStep, StepAction, StepBinding,
};
use rustman_domain::RunProfileId;
use std::collections::HashSet;
const CORRELATION_PLACEHOLDER: &str = "scenario-runtime-correlation";

pub mod capabilities;
mod inputs;
pub mod profiles;
pub mod portable;
pub mod reports;
pub mod review;
pub mod scopes;
pub mod streams;

pub struct CapturedScenario {
    plan: RunPlan,
    profile: ScenarioProfile,
    write_grant: Option<Vec<rustman_domain::request::RequestDefinition>>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScenarioReport {
    #[serde(default)]
    pub diagnostics: Vec<super::diagnostics::StepDiagnostic>,
    pub version: u32,
    pub profile_id: RunProfileId,
    pub steps: Vec<ScenarioStepIdentity>,
    pub report: RunReport,
    #[serde(default)]
    pub cleanup: Vec<scopes::ScopeCleanup>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScenarioStepIdentity {
    pub step_id: rustman_domain::StepId,
    pub request_id: Option<RequestId>,
}

impl DesktopWorkspace {
    pub async fn capture_scenario(
        &self,
        profile: ScenarioProfile,
        grpc: Option<&crate::grpc::GrpcService>,
    ) -> Result<CapturedScenario, StorageError> {
        profile.validate().map_err(StorageError::InvalidInput)?;
        let mut seen = HashSet::new();
        let unique: Vec<_> = profile
            .steps
            .iter()
            .filter_map(ScenarioStep::saved_request)
            .filter(|id| seen.insert(*id))
            .collect();
        let plan = self
            .capture_run_mode(
                profile.collection,
                &unique,
                profile.environment,
                profile.options.clone(),
                grpc,
                true,
            )
            .await?;
        CapturedScenario::from_plan(profile, plan, grpc)
    }
}

impl CapturedScenario {
    fn from_plan(profile: ScenarioProfile, mut plan: RunPlan, grpc: Option<&crate::grpc::GrpcService>) -> Result<Self, StorageError> {
        profile.validate().map_err(StorageError::InvalidInput)?;
        let saved = std::mem::take(&mut plan.requests);
        if saved.iter().any(|r| {
            r.definition
                .variables
                .iter()
                .any(|v| reserved_variable(v.key.trim()))
        }) || plan.environment.as_ref().is_some_and(|e| {
            e.value
                .entries
                .iter()
                .any(|v| reserved_variable(v.key.trim()))
        }) {
            return Err(StorageError::InvalidInput(
                "The run correlation variable is reserved".into(),
            ));
        }
        super::rules::merge_extracted(
            &mut plan.environment,
            plan.workspace,
            vec![
                (CORRELATION_VARIABLE.into(), CORRELATION_PLACEHOLDER.into()),
                (
                    STEP_CORRELATION_VARIABLE.into(),
                    CORRELATION_PLACEHOLDER.into(),
                ),
            ],
            &mut Default::default(),
        )
        .map_err(|_| {
            StorageError::InvalidInput("No capacity for the run correlation variable".into())
        })?;
        let mut bytes = 0;
        for step in &profile.steps {
            let mut request = match &step.source {
                ScenarioSource::PlcRead(input)=>RunRequest{id:step.execution_input_id(),rules:Default::default(),definition:rustman_domain::request::RequestDefinition::new(step.name.clone(),ProtocolDefinition::Industrial(rustman_domain::request::IndustrialInput::Plc(input.clone())))},
                ScenarioSource::SavedRequest(id) => saved.iter().find(|r| r.id == *id).ok_or(StorageError::InvalidDocument)?.clone(),
                ScenarioSource::ModbusRead(input) => RunRequest { id: step.execution_input_id(), rules: Default::default(), definition: rustman_domain::request::RequestDefinition::new(step.name.clone(), ProtocolDefinition::Industrial(rustman_domain::request::IndustrialInput::Modbus(input.clone()))) },
                ScenarioSource::OpcUa(input) => RunRequest {id:step.execution_input_id(),rules:Default::default(),definition:rustman_domain::request::RequestDefinition::new(step.name.clone(),ProtocolDefinition::Industrial(rustman_domain::request::IndustrialInput::OpcUa(input.clone())))},
            };
            request.definition.name = step.name.clone();
            request.rules = lower_rules(step, &request.definition, grpc)
                .map_err(StorageError::InvalidInput)?;
            // Bindings are resolved from run inputs immediately before execution.
            // This projection exposes their dependencies to ordinary preflight.
            for binding in &step.bindings {
                if matches!(&binding.source, BindingSource::Variable(name) if *name == binding.name)
                {
                    request
                        .definition
                        .variables
                        .retain(|row| row.key.trim() != binding.name);
                    continue;
                }
                let value = match &binding.source {
                    BindingSource::Literal(value) => value.clone(),
                    BindingSource::Variable(name) => format!("{{{{{name}}}}}"),
                };
                replace_binding(&mut request, &binding.name, value);
            }
            bytes += serde_json::to_vec(&request.definition)
                .map_err(|_| StorageError::InvalidDocument)?
                .len();
            if bytes > 8 * 1024 * 1024 {
                return Err(StorageError::InvalidInput(
                    "Scenario inputs exceed 8 MiB".into(),
                ));
            }
            plan.requests.push(request);
        }
        plan.name = profile.name.clone();
        Ok(CapturedScenario { plan, profile, write_grant:None })
    }
}

impl ScenarioReport {
    pub fn validate(&self) -> Result<(), StorageError> {
        if self.version != 1 || self.steps.is_empty() || self.steps.len() > MAX_REQUESTS {
            return Err(StorageError::InvalidDocument);
        }
        let mut ids = HashSet::new();
        if self.steps.iter().any(|step| !ids.insert(step.step_id)) {
            return Err(StorageError::InvalidDocument);
        }
        super::reports::validate_ordered(&self.report, self.report.workspace, false)?;
        if !self.diagnostics.is_empty() && (self.diagnostics.len() != self.report.results.len()
            || self.diagnostics.iter().zip(&self.report.results).enumerate().any(|(index, (d, row))| {
                d.position != index % self.steps.len() || d.iteration != row.iteration || d.dataset_row != row.dataset_row
                    || (row.status == StepStatus::Skipped) != d.cleanup.is_none()
                    || (row.status == StepStatus::Skipped) != (d.failure == super::diagnostics::FailureStage::Skipped)
                    || (d.failure == super::diagnostics::FailureStage::None && row.status != StepStatus::Passed && d.cleanup != Some(scopes::Cleanup::Unacknowledged))
                    || (row.status == StepStatus::Passed && (d.failure != super::diagnostics::FailureStage::None || d.cleanup != Some(scopes::Cleanup::Acknowledged)))
                    || (d.cleanup == Some(scopes::Cleanup::Unacknowledged) && self.report.status == RunStatus::Completed)
            })) { return Err(StorageError::InvalidDocument); }
        let mut cleanup_keys = HashSet::new();
        if self.cleanup.len() > 4000
            || self.cleanup.iter().any(|entry| {
                rustman_domain::scenario::validate_variable_name(&entry.scope).is_err()
                    || entry.iteration == 0
                    || entry.iteration > self.report.options.iterations
                    || entry
                        .dataset_row
                        .is_some_and(|row| row == 0 || row > self.report.dataset_rows)
                    || (self.report.dataset_rows > 0) != entry.dataset_row.is_some()
                    || !cleanup_keys.insert((
                        entry.iteration,
                        entry.dataset_row,
                        entry.scope.clone(),
                    ))
                    || (entry.outcome == scopes::Cleanup::Unacknowledged
                        && self.report.status == RunStatus::Completed)
            })
        {
            return Err(StorageError::InvalidDocument);
        }
        if self.report.results.len()
            != self.steps.len()
                * usize::from(self.report.options.iterations)
                * usize::from(self.report.dataset_rows).max(1)
            || self.report.results.iter().enumerate().any(|(index, row)| {
                (row.protocol == RunProtocol::Industrial) != self.steps[index % self.steps.len()].request_id.is_none() || row.request_id != self.steps[index % self.steps.len()].request_id.unwrap_or_else(|| self.steps[index % self.steps.len()].step_id.to_string().parse().expect("UUID step identity"))
            })
        {
            return Err(StorageError::InvalidDocument);
        }
        Ok(())
    }
    pub fn export(&self) -> Result<String, StorageError> {
        self.validate()?;
        let text = serde_json::to_string_pretty(
            &serde_json::json!({"format":"rustman-scenario-report", "version":1, "scenario":self}),
        )
        .map_err(|_| StorageError::InvalidDocument)?;
        if text.len() > super::reports::MAX_ARCHIVE_BYTES {
            return Err(StorageError::InvalidInput(
                "Scenario report exceeds 2 MiB".into(),
            ));
        }
        Ok(text)
    }
}

fn lower_rules(
    step: &ScenarioStep,
    definition: &rustman_domain::request::RequestDefinition,
    grpc: Option<&crate::grpc::GrpcService>,
) -> Result<rustman_domain::runner_rules::StepRules, String> {
    capabilities::validate(super::protocols::protocol_kind(definition), &step.source, &step.action)?;
    let protocol = &definition.protocol;
    let mut rules = step.rules.clone();
    let marker = match (&step.action, protocol) {
        (StepAction::SerialExchange{..},ProtocolDefinition::Serial(_)) => None,
        (StepAction::GrpcInputStream {responses,..},ProtocolDefinition::Grpc(input)) => {super::finite_streams::validate_grpc_inputs(input,grpc.ok_or("gRPC service unavailable")?,*responses)?;None},
        (StepAction::TcpExchange{..},ProtocolDefinition::Tcp(_)) | (StepAction::UdpExchange,ProtocolDefinition::Udp(_)) => None,
        (StepAction::CoapExchange {..}, ProtocolDefinition::Coap(_)) => None,
        (
            StepAction::Request,
            ProtocolDefinition::Http(_)
            | ProtocolDefinition::Graphql(_)
            | ProtocolDefinition::Grpc(_),
        ) => { super::protocols::request_support(definition, grpc)?; None },
        (StepAction::GraphqlSubscription {..}, ProtocolDefinition::Graphql(input)) => {
            super::protocols::validate_graphql_operation(&input.query, &input.operation_name, true)?;
            None
        }
        (StepAction::GrpcServerStream {..}, ProtocolDefinition::Grpc(input)) => {
            super::finite_streams::validate_grpc(input, grpc.ok_or("gRPC service unavailable")?)?;
            None
        }
        (StepAction::IndustrialRead | StepAction::OpcUaNotifications {..} | StepAction::ModbusWriteReadback {..}, ProtocolDefinition::Industrial(input)) => { input.validate()?; None },
        (StepAction::WebsocketEcho, ProtocolDefinition::Websocket(_)) => {
            Some(Assertion::WebsocketEcho)
        }
        (StepAction::SocketIoAck {..} | StepAction::SocketIoEvent(_), ProtocolDefinition::SocketIo(input)) if input.attachments.is_empty() => None,
        (StepAction::MqttPublish, ProtocolDefinition::Mqtt(_)) => Some(Assertion::MqttPublish),
        (StepAction::MqttRoundTrip, ProtocolDefinition::Mqtt(_)) => Some(Assertion::MqttRoundTrip),
        (StepAction::MqttCommand(_), ProtocolDefinition::Mqtt(input)) if !input.publish.retain => {
            Some(Assertion::MqttRoundTrip)
        }
        (
            StepAction::SseListen(_) | StepAction::CloseListener { .. },
            ProtocolDefinition::Sse(_),
        ) => None,
        (StepAction::AwaitEvent(event), ProtocolDefinition::Sse(_)) => {
            Some(Assertion::EqualsVariable {
                pointer: event.pointer.clone(),
                variable: event.variable.clone(),
                value_type: rustman_domain::runner_rules::ScalarType::String,
            })
        }
        _ => return Err("Step action does not match the saved request protocol".into()),
    };
    if let Some(marker) = marker {
        rules.assertions.push(marker);
    }
    super::preflight::validate_rules(
        super::protocols::protocol_kind(&rustman_domain::request::RequestDefinition {
            name: step.name.clone(),
            protocol: protocol.clone(),
            variables: vec![],
        }),
        &rules,
    )?;
    Ok(rules)
}

fn replace_binding(request: &mut RunRequest, name: &str, value: String) {
    request
        .definition
        .variables
        .retain(|row| row.key.trim() != name);
    request.definition.variables.insert(
        0,
        InputRow {
            enabled: true,
            key: name.into(),
            value,
        },
    );
}

impl CapturedScenario {
    /// Ephemeral approval of this exact captured profile, never a saved permission.
    pub fn authorize_industrial_writes(&mut self, reviewed:&ScenarioProfile)->Result<(),String> {
        if reviewed != &self.profile || self.plan.options!=self.profile.options || !self.plan.dataset.is_empty() {
            return Err("Write review is stale or a dataset would repeat writes; review a fresh capture".into());
        }
        reviewed.validate()?;
        self.write_grant=Some(self.plan.requests.iter().map(|r|r.definition.clone()).collect());
        Ok(())
    }
    pub fn total(&self) -> usize {
        self.plan.total()
    }
    pub fn profile(&self) -> &ScenarioProfile {
        &self.profile
    }
    pub fn plan_mut(&mut self) -> &mut RunPlan {
        &mut self.plan
    }
    pub async fn run(
        self,
        id: ExecutionId,
        started_at_ms: u64,
        executor: &dyn RunnerExecutor,
        cancellation: CancellationToken,
        progress: watch::Sender<RunProgress>,
    ) -> ScenarioReport {
        let runner = ScenarioExecutor {
            diagnostics: std::sync::Mutex::new(vec![]),
            writes_allowed: !self.profile.steps.iter().any(|s|matches!(s.action,StepAction::ModbusWriteReadback{..}))
                || (self.plan.dataset.is_empty() && self.plan.options==self.profile.options
                && self.write_grant.as_ref().is_some_and(|review| review.len()==self.plan.requests.len()
                    && review.iter().zip(&self.plan.requests).all(|(a,b)|a==&b.definition))),
            inner: executor,
            steps: &self.profile.steps,
            correlation: std::sync::Mutex::new(None),
            valid_inputs: !self
                .plan
                .dataset
                .iter()
                .any(|row| row.variables.iter().any(|v| reserved_variable(&v.name))),
        };
        let mut report = run_collection(
            self.plan,
            id,
            started_at_ms,
            &runner,
            cancellation,
            progress,
        )
        .await;
        for (index,row) in report.results.iter_mut().enumerate() {
            if matches!(self.profile.steps[index%self.profile.steps.len()].action,StepAction::ModbusWriteReadback{..}) && matches!(row.status,StepStatus::TimedOut|StepStatus::Canceled) {
                row.detail="Write outcome may be unknown after interruption; no replay or rollback".into();
            }
        }
        ScenarioReport {
            diagnostics: runner.diagnostics.lock().map(|v| v.clone()).unwrap_or_default(),
            cleanup: executor.listener_cleanup(),
            version: 1,
            profile_id: self.profile.id,
            steps: self
                .profile
                .steps
                .iter()
                .map(|step| ScenarioStepIdentity {
                    step_id: step.id,
                    request_id: step.saved_request(),
                })
                .collect(),
            report,
        }
    }
}

struct ScenarioExecutor<'a> {
    diagnostics: std::sync::Mutex<Vec<super::diagnostics::StepDiagnostic>>,
    writes_allowed: bool,
    inner: &'a dyn RunnerExecutor,
    steps: &'a [ScenarioStep],
    correlation: std::sync::Mutex<Option<String>>,
    valid_inputs: bool,
}

#[async_trait::async_trait]
impl RunnerExecutor for ScenarioExecutor<'_> {
    fn observe_step(&self, diagnostic: super::diagnostics::StepDiagnostic) {
        if let Ok(mut entries) = self.diagnostics.lock() { entries.push(diagnostic); }
    }
    fn isolates_iterations(&self) -> bool {
        true
    }
    fn prepare_iteration(
        &self,
        environment: &mut Option<Versioned<Environment>>,
        _: WorkspaceId,
    ) -> Result<(), &'static str> {
        if !self.writes_allowed {return Err("Industrial writes require fresh explicit run approval; no steps were executed");}
        if !self.valid_inputs {
            return Err("Dataset cannot overwrite the run correlation variable");
        }
        let row = environment
            .as_mut()
            .and_then(|e| {
                e.value
                    .entries
                    .iter_mut()
                    .find(|v| v.key == CORRELATION_VARIABLE)
            })
            .filter(|v| v.enabled && v.value == CORRELATION_PLACEHOLDER)
            .ok_or("The run correlation variable is reserved")?;
        let id = ExecutionId::new().to_string();
        row.value = id.clone();
        *self
            .correlation
            .lock()
            .map_err(|_| "Scenario context unavailable")? = Some(id);
        Ok(())
    }
    async fn finish_step(&self) -> Result<(), &'static str> {
        self.inner.finish_step().await
    }
    async fn finish_iteration(&self, iteration: u16, row: Option<u16>) -> Result<(), &'static str> {
        self.inner.finish_iteration(iteration, row).await
    }
    async fn execute(
        &self,
        request: &RunRequest,
        _: Option<Versioned<Environment>>,
        _: CancellationToken,
    ) -> StepCompletion {
        StepCompletion::failed(
            super::protocols::protocol_kind(&request.definition),
            "Scenario step position is required",
        )
    }
    async fn execute_at(
        &self,
        position: usize,
        request: &RunRequest,
        environment: Option<Versioned<Environment>>,
        cancellation: CancellationToken,
    ) -> StepCompletion {
        let valid_correlation = self.correlation.lock().ok().is_some_and(|id| {
            environment.as_ref().is_some_and(|e| {
                e.value.entries.iter().any(|v| {
                    v.enabled && v.key == CORRELATION_VARIABLE && Some(&v.value) == id.as_ref()
                })
            })
        });
        if !valid_correlation {
            return StepCompletion::failed(
                super::protocols::protocol_kind(&request.definition),
                "Run correlation was changed or removed",
            );
        }
        let Some(step) = self
            .steps
            .get(position)
            .filter(|s| s.execution_input_id() == request.id)
        else {
            return StepCompletion::failed(
                super::protocols::protocol_kind(&request.definition),
                "Scenario step identity mismatch",
            );
        };
        let mut environment = environment;
        let correlation = self
            .correlation
            .lock()
            .ok()
            .and_then(|v| v.clone())
            .unwrap_or_default();
        if let Some(row) = environment.as_mut().and_then(|e| {
            e.value
                .entries
                .iter_mut()
                .find(|v| v.key == STEP_CORRELATION_VARIABLE)
        }) {
            row.value = format!("{correlation}:{}", step.id);
        } else {
            return StepCompletion::failed(
                super::protocols::protocol_kind(&request.definition),
                "Step correlation is unavailable",
            );
        }
        let mut request = request.clone();
        for binding in &step.bindings {
            let value = match &binding.source {
                BindingSource::Literal(value) => Some(value.clone()),
                BindingSource::Variable(name) => environment.as_ref().and_then(|env| {
                    env.value
                        .entries
                        .iter()
                        .find(|row| row.enabled && row.key.trim() == name)
                        .map(|row| row.value.clone())
                }),
            };
            let Some(value) = value else {
                return StepCompletion::failed(
                    super::protocols::protocol_kind(&request.definition),
                    "Scenario binding has no run-local value",
                );
            };
            replace_binding(&mut request, &binding.name, value);
        }
        let mut completion = self
            .inner
            .execute_action(position, &step.action, &request, environment, cancellation)
            .await;
        if let Some(update) = completion.environment_update.as_mut() {
            if let Some(row) = update
                .entries
                .iter_mut()
                .find(|v| v.key == STEP_CORRELATION_VARIABLE)
            {
                row.value = CORRELATION_PLACEHOLDER.into();
            }
        }
        completion
    }
}
