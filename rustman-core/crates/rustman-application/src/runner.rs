//! Sequential saved finite-request workflows, independent of widgets and concrete transports.
use crate::{
    catalog::Versioned,
    domain::{
        catalog::Environment, request::RequestDefinition, CollectionId, ExecutionId, RequestId,
        WorkspaceId,
    },
    http_execution::{EnvironmentUpdate, HttpCompletion, HttpOutcome},
};
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;

pub const MAX_REQUESTS: usize = 100;
pub const MAX_STEPS: usize = 1000;
pub(crate) mod protocols;
pub mod reports;
pub use protocols::{request_support, MixedRunnerExecutor};

pub use rustman_domain::runner::{RunOptions, RunProfile};
pub mod fixtures;
pub mod inputs;
pub mod diagnostics;
pub mod preflight;
pub mod profiles;
pub mod rules;
pub mod websocket;
pub mod mqtt;
pub mod socketio;
pub mod finite_streams;
pub mod coap;
pub mod raw;
pub mod industrial;
pub mod scenario;

#[derive(Clone)]
pub struct RunRequest {
    pub rules: rustman_domain::runner_rules::StepRules,
    pub id: RequestId,
    pub definition: RequestDefinition,
}

/// Created only from an authoritative workspace projection. No Debug reveals inputs.
#[derive(Clone)]
pub struct RunPlan {
    pub(crate) dataset: Vec<inputs::DatasetRow>,
    pub(crate) fixtures: Vec<rustman_domain::runner::WorkflowFixture>,
    pub(crate) workspace: WorkspaceId,
    pub(crate) collection: CollectionId,
    pub(crate) name: String,
    pub(crate) requests: Vec<RunRequest>,
    pub(crate) environment: Option<Versioned<Environment>>,
    pub(crate) options: RunOptions,
}
impl RunPlan {
    pub fn api_key_configs(
        &self,
    ) -> Result<Vec<rustman_domain::authentication::ApiKeyAuth>, String> {
        use rustman_domain::{
            authentication::SessionAuthorization,
            request::{Authorization, ProtocolDefinition},
        };
        let mut configs = Vec::<rustman_domain::authentication::ApiKeyAuth>::new();
        for request in &self.requests {
            let key = match &request.definition.protocol {
                ProtocolDefinition::Http(input) => match &input.auth {
                    Authorization::ApiKey(key) => Some(key),
                    _ => None,
                },
                ProtocolDefinition::Websocket(input) => match &input.security.authentication {
                    Some(SessionAuthorization::ApiKey(key)) => Some(key),
                    _ => None,
                },
                ProtocolDefinition::Graphql(input) => match &input.security.authentication {
                    Some(SessionAuthorization::ApiKey(key)) => Some(key),
                    _ => None,
                },
                ProtocolDefinition::Grpc(input) => match &input.security.authentication {
                    Some(SessionAuthorization::ApiKey(key)) => Some(key),
                    _ => None,
                },
                _ => None,
            };
            if let Some(key) = key {
                if let Some(old) = configs.iter().find(|c| c.credential == key.credential) {
                    if old != key {
                        return Err(
                            "One credential ID has conflicting request configurations".into()
                        );
                    }
                } else {
                    configs.push(key.clone());
                }
            }
        }
        Ok(configs)
    }
    pub fn total(&self) -> usize {
        self.requests.len() * usize::from(self.options.iterations) * self.dataset.len().max(1)
    }
    pub fn apply_rules(
        &mut self,
        entries: &[rustman_domain::runner_rules::RequestRules],
    ) -> Result<(), String> {
        if entries.len() > self.requests.len()
            || serde_json::to_vec(entries)
                .map_err(|_| "Invalid workflow rules")?
                .len()
                > 512 * 1024
        {
            return Err("Workflow rules exceed the plan limit".into());
        }
        let mut seen = std::collections::HashSet::new();
        for entry in entries {
            let request = self
                .requests
                .iter()
                .find(|r| r.id == entry.request_id)
                .ok_or("Rules reference an unselected request")?;
            if !seen.insert(entry.request_id) {
                return Err("Duplicate request rules".into());
            }
            validate_request_rules(&request.definition, &entry.rules)?;
        }
        for request in &mut self.requests {
            request.rules = entries
                .iter()
                .find(|e| e.request_id == request.id)
                .map(|e| e.rules.clone())
                .unwrap_or_default();
        }
        Ok(())
    }
}

#[derive(Clone, Debug)]
pub struct RunCandidate {
    pub protocol: RunProtocol,
    pub id: RequestId,
    pub name: String,
    pub supported: bool,
    pub unsupported_reason: Option<String>,
}
#[derive(Clone, Debug)]
pub struct RunCatalog {
    pub collection: CollectionId,
    pub name: String,
    pub requests: Vec<RunCandidate>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum StepStatus {
    Passed,
    Failed,
    TimedOut,
    Canceled,
    Skipped,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum RunStatus {
    Completed,
    Failed,
    Canceled,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum RunProtocol {
    Redis,
    Nats,
    Serial,
    Tcp,
    Udp,
    Coap,
    Industrial,
    #[default]
    Http,
    Graphql,
    Grpc,
    WebSocket,
    Mqtt,
    Sse,
    SocketIo,
}
impl RunProtocol {
    pub fn label(self) -> &'static str {
        match self {
            Self::Redis => "Redis (interactive only)",
            Self::Nats => "NATS (interactive only)",
            Self::Serial => "Serial",
            Self::Tcp => "TCP",
            Self::Udp => "UDP",
            Self::Coap => "CoAP",
            Self::Http => "HTTP",
            Self::Graphql => "GraphQL",
            Self::Grpc => "gRPC",
            Self::WebSocket => "WebSocket",
            Self::Mqtt => "MQTT",
            Self::Sse => "SSE",
            Self::SocketIo => "Socket.IO",
            Self::Industrial => "Industrial",
        }
    }
}

/// Contains only report-safe summary data and run-local environment mutations.
pub struct StepCompletion {
    pub failure_stage: diagnostics::FailureStage,
    pub rules: Vec<rules::RuleResult>,
    pub extracted: Vec<(String, String)>,
    pub protocol: RunProtocol,
    pub status: StepStatus,
    pub http_status: Option<u16>,
    pub grpc_status: Option<i32>,
    pub passed_tests: usize,
    pub failed_tests: usize,
    pub detail: &'static str,
    pub environment_update: Option<EnvironmentUpdate>,
}
impl StepCompletion {
    pub fn failed(protocol: RunProtocol, detail: &'static str) -> Self {
        Self {
            failure_stage: diagnostics::FailureStage::Unknown,
            rules: vec![],
            extracted: vec![],
            protocol,
            status: StepStatus::Failed,
            http_status: None,
            grpc_status: None,
            passed_tests: 0,
            failed_tests: 0,
            detail,
            environment_update: None,
        }
    }
    fn from_http(completion: HttpCompletion) -> Self {
        let http_status = completion
            .response
            .status_code
            .as_deref()
            .and_then(|s| s.split_whitespace().next()?.parse().ok());
        let passed_tests = completion
            .response
            .test_results
            .iter()
            .filter(|t| t.passed)
            .count();
        let failed_tests = completion.response.test_results.len() - passed_tests;
        let status = match completion.outcome {
            HttpOutcome::Completed
                if http_status.is_some_and(|c| (200..400).contains(&c)) && failed_tests == 0 =>
            {
                StepStatus::Passed
            }
            HttpOutcome::Canceled => StepStatus::Canceled,
            HttpOutcome::TimedOut => StepStatus::TimedOut,
            _ => StepStatus::Failed,
        };
        Self {
            failure_stage: match completion.outcome {
                HttpOutcome::Completed if failed_tests > 0 => diagnostics::FailureStage::BusinessRule,
                HttpOutcome::Completed => diagnostics::FailureStage::Protocol,
                _ => diagnostics::FailureStage::Unknown,
            },
            rules: vec![],
            extracted: vec![],
            protocol: RunProtocol::Http,
            status,
            http_status,
            grpc_status: None,
            passed_tests,
            failed_tests,
            detail: match status {
                StepStatus::Passed => "HTTP and assertions passed",
                StepStatus::Canceled => "Request canceled",
                StepStatus::TimedOut => completion.diagnostic,
                _ => completion.diagnostic,
            },
            environment_update: completion.environment_update,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct StepResult {
    #[serde(default)]
    pub dataset_row: Option<u16>,
    #[serde(default)]
    pub rules: Vec<rules::RuleResult>,
    pub request_id: RequestId,
    pub name: String,
    pub iteration: u16,
    pub status: StepStatus,
    #[serde(default)]
    pub protocol: RunProtocol,
    #[serde(default)]
    pub grpc_status: Option<i32>,
    pub http_status: Option<u16>,
    pub elapsed_ms: u64,
    pub passed_tests: usize,
    pub failed_tests: usize,
    pub detail: String,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RunReport {
    #[serde(default)]
    pub dataset_rows: u16,
    pub version: u32,
    pub id: ExecutionId,
    pub workspace: WorkspaceId,
    pub collection: CollectionId,
    pub name: String,
    pub started_at_ms: u64,
    pub elapsed_ms: u64,
    pub options: RunOptions,
    pub status: RunStatus,
    pub results: Vec<StepResult>,
}
#[derive(Clone, Debug)]
pub struct RunProgress {
    pub id: ExecutionId,
    pub completed: usize,
    pub total: usize,
    pub active: Option<String>,
}

#[async_trait::async_trait]
pub trait RunnerExecutor: Send + Sync {
    fn observe_step(&self, _: diagnostics::StepDiagnostic) {}
    fn isolates_iterations(&self) -> bool { false }

    fn prepare_iteration(
        &self,
        _: &mut Option<Versioned<Environment>>,
        _: WorkspaceId,
    ) -> Result<(), &'static str> { Ok(()) }

    /// Position belongs to a captured plan, not to a saved request identity.
    async fn execute_at(
        &self,
        position: usize,
        request: &RunRequest,
        environment: Option<Versioned<Environment>>,
        cancellation: CancellationToken,
    ) -> StepCompletion {
        let _ = position;
        match rules::resolve_variables(request, &environment) {
            Ok(request) => self.execute(&request, environment, cancellation).await,
            Err(reason) => StepCompletion::failed(protocols::protocol_kind(&request.definition), reason),
        }
    }

    /// Called even when execute is dropped at the step deadline or on Stop.
    async fn finish_step(&self) -> Result<(), &'static str> {
        Ok(())
    }

    async fn finish_iteration(&self, _: u16, _: Option<u16>) -> Result<(), &'static str> { Ok(()) }

    fn listener_cleanup(&self) -> Vec<scenario::scopes::ScopeCleanup> { vec![] }

    /// Explicit authored actions are admitted by the host, never inferred from payloads.
    async fn execute_action(
        &self,
        position: usize,
        action: &rustman_domain::scenario::StepAction,
        request: &RunRequest,
        environment: Option<Versioned<Environment>>,
        cancellation: CancellationToken,
    ) -> StepCompletion {
        if !matches!(action, rustman_domain::scenario::StepAction::Request | rustman_domain::scenario::StepAction::WebsocketEcho | rustman_domain::scenario::StepAction::MqttPublish | rustman_domain::scenario::StepAction::MqttRoundTrip) {
            return StepCompletion::failed(protocols::protocol_kind(&request.definition), "Scenario action is unavailable in this host");
        }
        self.execute_at(position, request, environment, cancellation).await
    }

    async fn execute(
        &self,
        request: &RunRequest,
        environment: Option<Versioned<Environment>>,
        cancellation: CancellationToken,
    ) -> StepCompletion;
}

pub struct HttpRunnerExecutor {
    pub scripts: std::sync::Arc<dyn crate::script::ScriptExecutor>,
    pub transport: std::sync::Arc<dyn crate::http_execution::HttpTransport>,
    pub artifacts: std::sync::Arc<dyn crate::preparation::ArtifactReader>,
    pub preparation: crate::preparation::PreparationOptions,
    pub dynamic: std::sync::Arc<dyn Fn() -> crate::environment::DynamicValues + Send + Sync>,
}
#[async_trait::async_trait]
impl RunnerExecutor for HttpRunnerExecutor {
    async fn execute(
        &self,
        request: &RunRequest,
        environment: Option<Versioned<Environment>>,
        cancellation: CancellationToken,
    ) -> StepCompletion {
        let mut completion = crate::http_execution::execute_http_request(
            crate::http_execution::HttpExecutionRequest {
                request_id: request.id,
                execution_id: ExecutionId::new(),
                definition: request.definition.clone(),
                environment,
                dynamic: (self.dynamic)(),
                script_executor: self.scripts.clone(),
                preparation_options: self.preparation.clone(),
                cancellation,
            },
            self.artifacts.as_ref(),
            self.transport.as_ref(),
        )
        .await;
        let binary = completion.response.binary.take();
        let body = std::mem::take(&mut completion.response.body);
        let mut result = StepCompletion::from_http(completion);
        if let Some(binary) = binary {
            match binary.bytes() {
                Ok(bytes) => rules::apply_bytes(&mut result, bytes, &request.rules),
                Err(_) => { result.status = StepStatus::Failed; result.detail = "Complete binary response was not retained"; }
            }
        } else {
            rules::apply(&mut result, &body, &request.rules);
        }
        result
    }
}

pub async fn run_collection(
    plan: RunPlan,
    id: ExecutionId,
    started_at_ms: u64,
    executor: &dyn RunnerExecutor,
    cancellation: CancellationToken,
    progress: watch::Sender<RunProgress>,
) -> RunReport {
    let started = Instant::now();
    let total = plan.total();
    let mut report = RunReport {
        version: if plan.dataset.is_empty() { 1 } else { 2 },
        dataset_rows: plan.dataset.len() as u16,
        id,
        workspace: plan.workspace,
        collection: plan.collection,
        name: plan.name,
        started_at_ms,
        elapsed_ms: 0,
        options: plan.options,
        status: RunStatus::Completed,
        results: Vec::with_capacity(total),
    };
    let mut stopped = false;
    for dataset_index in 0..plan.dataset.len().max(1) {
        let mut environment = plan.environment.clone();
        let mut extracted = std::collections::BTreeMap::new();
        if let Some(data) = plan.dataset.get(dataset_index) {
            if rules::merge_extracted(
                &mut environment,
                plan.workspace,
                data.variables
                    .iter()
                    .map(|v| (v.name.clone(), v.value.clone()))
                    .collect(),
                &mut Default::default(),
            )
            .is_err()
            {
                report.status = RunStatus::Failed;
                stopped = true;
            }
        }
        let initial_environment = environment.clone();
        for iteration in 1..=report.options.iterations {
            if executor.isolates_iterations() {
                environment = initial_environment.clone();
                extracted.clear();
            }
            let preparation = if stopped { Ok(()) } else {
                executor.prepare_iteration(&mut environment, plan.workspace)
            };
            for (position, request) in plan.requests.iter().enumerate() {
                if !stopped && !report.results.is_empty() && report.options.delay_ms > 0 {
                    tokio::select! { biased; _ = cancellation.cancelled() => {}, _ = tokio::time::sleep(Duration::from_millis(report.options.delay_ms)) => {} }
                }
                if cancellation.is_cancelled() {
                    report.status = RunStatus::Canceled;
                    stopped = true;
                }
                let mut row = StepResult {
                    dataset_row: (!plan.dataset.is_empty()).then_some((dataset_index + 1) as u16),
                    rules: vec![],
                    request_id: request.id,
                    name: request.definition.name.clone(),
                    iteration,
                    status: StepStatus::Skipped,
                    protocol: protocols::protocol_kind(&request.definition),
                    grpc_status: None,
                    http_status: None,
                    elapsed_ms: 0,
                    passed_tests: 0,
                    failed_tests: 0,
                    detail: "Not executed".into(),
                };
                let mut failure = diagnostics::FailureStage::Skipped;
                let mut cleanup = None;
                if !stopped {
                    progress.send_replace(RunProgress {
                        id,
                        completed: report.results.len(),
                        total,
                        active: Some(row.name.clone()),
                    });
                    let step_started = Instant::now();
                    let token = cancellation.child_token();
                    let outcome = if let Err(reason) = preparation {
                        stopped = true;
                        Some(Ok(StepCompletion::failed(row.protocol, reason)))
                    } else { tokio::select! {
                        biased;
                        _ = cancellation.cancelled() => None,
                        result = tokio::time::timeout(Duration::from_millis(report.options.timeout_ms), executor.execute_at(position, request, environment.clone(), token.clone())) => Some(result),
                    }};
                    token.cancel();
                    row.elapsed_ms =
                        step_started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64;
                    match outcome {
                        None => {
                            failure = diagnostics::FailureStage::Canceled;
                            row.status = StepStatus::Canceled;
                            row.detail = "Canceled by user".into();
                        }
                        Some(Err(_)) => {
                            failure = diagnostics::FailureStage::Deadline;
                            row.status = StepStatus::TimedOut;
                            row.detail = "Step deadline exceeded".into();
                        }
                        Some(Ok(completion)) => {
                            failure = if preparation.is_err() { diagnostics::FailureStage::Preparation }
                                else { diagnostics::FailureStage::completion(&completion) };
                            row.rules = completion.rules;
                            row.protocol = completion.protocol;
                            row.http_status = completion.http_status;
                            row.grpc_status = completion.grpc_status;
                            row.passed_tests = completion.passed_tests;
                            row.failed_tests = completion.failed_tests;
                            row.status = completion.status;
                            row.detail = completion.detail.into();
                            if let (Some(current), Some(update)) =
                                (environment.as_mut(), completion.environment_update)
                            {
                                if current.value.id == update.environment_id {
                                    current.value.entries = update.entries;
                                }
                            }
                            if completion.status == StepStatus::Passed
                                && rules::merge_extracted(
                                    &mut environment,
                                    plan.workspace,
                                    completion.extracted,
                                    &mut extracted,
                                )
                                .is_err()
                            {
                                row.status = StepStatus::Failed;
                                failure = diagnostics::FailureStage::Preparation;
                                row.detail = "Run-local variable limit exceeded".into();
                            }
                        }
                    }
                    let cleaned = executor.finish_step().await;
                    cleanup = Some(if cleaned.is_ok() { scenario::scopes::Cleanup::Acknowledged } else { scenario::scopes::Cleanup::Unacknowledged });
                    if let Err(reason) = cleaned {
                        row.status = StepStatus::Failed;
                        row.detail = reason.into();
                        report.status = RunStatus::Failed;
                        stopped = true;
                    }
                    if row.status == StepStatus::Canceled {
                        report.status = RunStatus::Canceled;
                        stopped = true;
                    } else if row.status != StepStatus::Passed {
                        report.status = RunStatus::Failed;
                        stopped |= report.options.stop_on_failure;
                    }
                }
                executor.observe_step(diagnostics::StepDiagnostic { position, iteration, dataset_row: row.dataset_row, failure, cleanup });
                report.results.push(row);
                progress.send_replace(RunProgress {
                    id,
                    completed: report.results.len(),
                    total,
                    active: None,
                });
            }
            if executor.finish_iteration(iteration, (!plan.dataset.is_empty()).then_some((dataset_index+1) as u16)).await.is_err() {
                report.status = RunStatus::Failed;
                stopped = true;
            }
        }
    }
    report.elapsed_ms = started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64;
    progress.send_replace(RunProgress {
        id,
        completed: report.results.len(),
        total,
        active: None,
    });
    report
}

/// Shared protocol-aware validation for saved and portable workflow rules.
pub fn validate_request_rules(
    definition: &rustman_domain::request::RequestDefinition,
    rules: &rustman_domain::runner_rules::StepRules,
) -> Result<(), String> {
    preflight::validate_rules(protocols::protocol_kind(definition), rules)
}
