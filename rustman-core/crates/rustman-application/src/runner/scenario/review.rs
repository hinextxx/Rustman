//! Metadata-only review: no executor, artifact reader, token acquisition or fixture owner.
use super::{capabilities::ActionKind, BindingSource, CapturedScenario, StepAction};
use crate::{preparation::PreparationOptions, runner::preflight::InputRequirement};
use rustman_domain::{
    request::ProtocolDefinition, scenario::ReplyBoundary, tls::TlsProfileRef, RunProfileId, StepId,
};

#[derive(Clone, Debug)]
pub struct ScenarioReview {
    pub id: RunProfileId,
    pub name: String,
    pub iterations: u16,
    pub timeout_ms: u64,
    pub total: usize,
    pub steps: Vec<ReviewedStep>,
    pub requirements: Vec<InputRequirement>,
    pub missing: Vec<InputRequirement>,
    pub unavailable_credentials: Vec<usize>,
    pub notices: Vec<String>,
}
#[derive(Clone, Debug)]
pub struct ReviewedStep {
    pub id: StepId,
    pub name: String,
    pub action: ActionKind,
    pub budget: String,
    pub mutating: bool,
    pub bindings: Vec<String>,
    pub extracted: Vec<String>,
}
impl CapturedScenario {
    pub fn review(&self, options: &PreparationOptions) -> Result<ScenarioReview, String> {
        let requirements = self.input_requirements()?;
        let missing = self.plan.missing_inputs_with_bindings(&options.authentication, false, &self.profile.steps)?;
        let mut notices = vec![
            "Static review only; no network, scripts, token acquisition, request-artifact reads or managed services started. Run captures and validates again.".into(),
            "Budgets exclude a run-local dataset. Extracted/script-generated values and endpoint availability are checked during execution.".into(),
        ];
        if let Some(environment) = &self.plan.environment {
            let names = environment
                .value
                .entries
                .iter()
                .filter(|v| v.enabled)
                .map(|v| v.key.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            if !names.is_empty() {
                notices.push(format!("Environment variable names: {names}"));
            }
        }
        let mut unavailable_credentials = vec![];
        for (index, request) in self.plan.requests.iter().enumerate() {
            let selection = match &request.definition.protocol {
                ProtocolDefinition::Http(v) => v.tls_profile.as_ref(),
                ProtocolDefinition::Mqtt(v) => v.tls_profile.as_ref(),
                p => p.http_security().and_then(|s| s.tls_profile.as_ref()),
            };
            if let Some(selection) = selection {
                validate_tls(selection, options, index + 1)?;
            }
            if let Some(auth) = request.definition.protocol.session_authorization() {
                if let rustman_domain::authentication::SessionAuthorization::OAuth(config) = &auth {
                    if let Some(selection) = &config.token_tls_profile {
                        validate_tls(selection, options, index + 1)?;
                    }
                }
                if options.authentication.credential_guard(&auth).map_or(true, |guard| guard.check().is_err()) {
                    unavailable_credentials.push(index + 1);
                    notices.push(format!("Step {}: session credential is missing or no longer matches; configure it before Run. Review does not obtain credentials.", index + 1));
                }
            }
        }
        let steps = self.profile.steps.iter().zip(&self.plan.requests).map(|(step, request)| {
            let mut bindings = request.definition.variables.iter().filter(|r| r.enabled && !step.bindings.iter().any(|b| b.name == r.key))
                .map(|r| format!("{}: saved request variable", r.key)).collect::<Vec<_>>();
            bindings.extend(step.bindings.iter().map(|binding| match &binding.source {
                BindingSource::Literal(_) => format!("{}: saved literal (value omitted)", binding.name),
                BindingSource::Variable(name) => format!("{}: variable {name} (environment, prior extraction or run input)", binding.name),
            }));
            let budget = match &step.action {
                StepAction::TcpExchange { reply } | StepAction::SerialExchange { reply } => match reply {
                    ReplyBoundary::Bytes { count } => format!("{count} reply bytes"),
                    ReplyBoundary::Delimiter { bytes, max_bytes } => format!("{}-byte delimiter / {max_bytes} byte budget", bytes.len()),
                },
                StepAction::GrpcInputStream { messages, responses } => format!("{} inputs / {responses} replies", messages.len() + 1),
                StepAction::GrpcServerStream { messages } | StepAction::GraphqlSubscription { messages } => format!("{messages} messages"),
                StepAction::OpcUaNotifications { observations } => format!("{observations} fresh snapshots"),
                StepAction::SocketIoAck { timeout_ms } => format!("ACK budget {timeout_ms} ms"),
                StepAction::SseListen(v) => format!("Listener {} / lifetime {} ms", v.scope, v.lifetime_ms),
                StepAction::AwaitEvent(v) => format!("Await listener {}", v.scope),
                StepAction::CloseListener { scope } => format!("Close listener {scope}"),
                _ => "One finite operation".into(),
            };
            // Mutating means capable of remote side effects, not permission to execute.
            let mutating = match &step.action {
                StepAction::IndustrialRead | StepAction::OpcUaNotifications { .. } | StepAction::SseListen(_) | StepAction::AwaitEvent(_) | StepAction::CloseListener { .. } => false,
                StepAction::Request => !matches!(&request.definition.protocol, ProtocolDefinition::Http(h) if matches!(h.method, rustman_domain::request::HttpMethod::Get | rustman_domain::request::HttpMethod::Head | rustman_domain::request::HttpMethod::Options)),
                _ => true,
            };
            ReviewedStep { id: step.id, name: step.name.clone(), action: ActionKind::of(&step.action), budget, mutating, bindings,
                extracted: step.rules.extractors.iter().map(|e| e.variable.clone()).collect() }
        }).collect();
        Ok(ScenarioReview {
            id: self.profile.id,
            name: self.profile.name.clone(),
            iterations: self.profile.options.iterations,
            timeout_ms: self.profile.options.timeout_ms,
            total: self.total(),
            steps,
            requirements,
            missing,
            unavailable_credentials,
            notices,
        })
    }
}
fn validate_tls(
    selection: &TlsProfileRef,
    options: &PreparationOptions,
    step: usize,
) -> Result<(), String> {
    let TlsProfileRef::Profile { id } = selection else {
        return Err(format!(
            "Step {step}: imported TLS reference needs a local profile"
        ));
    };
    let profile = options
        .tls_profiles
        .iter()
        .find(|p| p.id == *id && p.enabled)
        .ok_or_else(|| format!("Step {step}: selected TLS profile is missing or disabled"))?;
    crate::tls::validate_profiles(std::slice::from_ref(profile))
        .map_err(|_| format!("Step {step}: invalid TLS profile configuration"))
}
