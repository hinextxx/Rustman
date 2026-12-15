//! Authored finite steps; saved request identities are not execution identities.
use crate::runner::RunOptions;
use crate::runner_rules::{Assertion, StepRules};
use crate::{CollectionId, EnvironmentId, RequestId, RunProfileId, StepId};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

pub const MAX_SCENARIO_BYTES: usize = 512 * 1024;
pub const CORRELATION_VARIABLE: &str = "RUN_CORRELATION_ID";
pub const STEP_CORRELATION_VARIABLE: &str = "STEP_CORRELATION_ID";
pub fn reserved_variable(name: &str) -> bool {
    matches!(name, CORRELATION_VARIABLE | STEP_CORRELATION_VARIABLE)
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ScenarioProfile {
    pub version: u32,
    pub id: RunProfileId,
    pub name: String,
    pub collection: CollectionId,
    pub environment: Option<EnvironmentId>,
    pub options: RunOptions,
    pub steps: Vec<ScenarioStep>,
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ScenarioStep {
    pub id: StepId,
    pub name: String,
    pub source: ScenarioSource,
    pub action: StepAction,
    pub bindings: Vec<StepBinding>,
    pub rules: StepRules,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum ScenarioSource {
    SavedRequest(RequestId),
    ModbusRead(crate::request::IndustrialDefinition),
    OpcUa(crate::request::OpcUaDefinition),
    PlcRead(crate::request::PlcReadDefinition),
}
impl ScenarioStep {
    pub fn saved_request(&self) -> Option<RequestId> {
        match self.source { ScenarioSource::SavedRequest(id) => Some(id), _ => None }
    }
    /// Inline sources use the step's identity only inside the shared execution loop.
    pub fn execution_input_id(&self) -> RequestId {
        self.saved_request().unwrap_or_else(|| self.id.to_string().parse().expect("UUID step identity"))
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum StepAction {
    Request,
    CoapExchange { code: String },
    TcpExchange { reply: ReplyBoundary },
    UdpExchange,
    SerialExchange { reply: ReplyBoundary },
    GrpcInputStream { messages: Vec<String>, responses: u16 },
    IndustrialRead,
    ModbusWriteReadback { value: String },
    OpcUaNotifications { observations: u16 },
    WebsocketEcho,
    MqttPublish,
    MqttRoundTrip,
    MqttCommand(MqttReply),
    SocketIoAck { timeout_ms: u64 },
    SocketIoEvent(SocketIoReply),
    GraphqlSubscription { messages: u16 },
    GrpcServerStream { messages: u16 },
    SseListen(SseListen),
    AwaitEvent(EventMatch),
    CloseListener { scope: String },
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SocketIoReply {
    pub event: String,
    pub command_pointer: String,
    pub reply_pointer: String,
}

/// Application reply boundaries, never inferred from transport read fragments.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum ReplyBoundary {
    Bytes { count: u32 },
    Delimiter { bytes: Vec<u8>, max_bytes: u32 },
}
impl ReplyBoundary {
    pub fn validate(&self) -> Result<(), String> {
        match self {
            Self::Bytes { count } if (1..=65536).contains(count) => Ok(()),
            Self::Delimiter { bytes, max_bytes } if !bytes.is_empty() && bytes.len() <= 16
                && (1..=65536).contains(max_bytes) && bytes.len() <= *max_bytes as usize => Ok(()),
            _ => Err("Reply needs 1-65536 bytes, or a 1-16 byte delimiter within that budget".into()),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SseListen {
    pub scope: String,
    pub lifetime_ms: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct EventMatch {
    pub scope: String,
    pub pointer: String,
    pub variable: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct MqttReply {
    pub topic: String,
    pub command_pointer: String,
    pub reply_pointer: String,
}

impl MqttReply {
    pub fn validate(&self) -> Result<(), String> {
        if self.topic.trim().is_empty()
            || self.topic.len() > 1024
            || self
                .topic
                .chars()
                .any(|c| c.is_control() || c == '+' || c == '#')
        {
            return Err(
                "Use an exact MQTT reply topic of 1-1024 bytes; wildcards are not supported".into(),
            );
        }
        let literal = self
            .topic
            .replace("{{RUN_CORRELATION_ID}}", "")
            .replace("{{STEP_CORRELATION_ID}}", "");
        if literal.contains("{{") || literal.contains("<<") {
            return Err("Reply topics support only generated RUN_CORRELATION_ID or STEP_CORRELATION_ID templates".into());
        }
        for pointer in [&self.command_pointer, &self.reply_pointer] {
            StepRules {
                assertions: vec![Assertion::Exists {
                    pointer: pointer.clone(),
                }],
                extractors: vec![],
            }
            .validate()?;
        }
        Ok(())
    }
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct StepBinding {
    pub name: String,
    pub source: BindingSource,
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(
    tag = "kind",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub enum BindingSource {
    Literal(String),
    Variable(String),
}

impl std::fmt::Debug for ScenarioProfile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ScenarioProfile")
            .field("id", &self.id)
            .field("steps", &self.steps.len())
            .finish_non_exhaustive()
    }
}

/// Shared validation for visual authoring, imports and saved scenarios.
pub fn validate_bindings(bindings: &[StepBinding]) -> Result<(), String> {
    if bindings.len() > 128 {
        return Err("At most 128 bindings per step".into());
    }
    let mut names = HashSet::new();
    let mut bytes = 0;
    for binding in bindings {
        validate_variable_name(&binding.name)?;
        if reserved_variable(&binding.name) {
            return Err("The run correlation variable is read-only".into());
        }
        if !names.insert(&binding.name) {
            return Err("Duplicate step binding name".into());
        }
        let value = match &binding.source {
            BindingSource::Literal(value) => {
                if value.contains("{{") || value.contains("<<") {
                    return Err("Literal bindings cannot contain templates; choose a variable binding".into());
                }
                value
            }
            BindingSource::Variable(name) => {
                validate_variable_name(name)?;
                name
            }
        };
        if value.len() > 16 * 1024 {
            return Err("Step binding exceeds 16 KiB".into());
        }
        bytes += binding.name.len() + value.len();
    }
    if bytes > 64 * 1024 {
        return Err("Step bindings exceed 64 KiB".into());
    }
    Ok(())
}

pub fn validate_variable_name(name: &str) -> Result<(), String> {
    if name.is_empty()
        || name.len() > 128
        || !name
            .bytes()
            .enumerate()
            .all(|(i, c)| c == b'_' || c.is_ascii_alphabetic() || (i > 0 && c.is_ascii_digit()))
    {
        return Err("Use an ASCII variable identifier of 1-128 bytes".into());
    }
    Ok(())
}

impl ScenarioProfile {
    pub fn validate(&self) -> Result<(), String> {
        if self.version != 1 {
            return Err("Unsupported scenario format version; existing data is unchanged".into());
        }
        crate::catalog::validate_name(&self.name).map_err(|_| "Invalid scenario name")?;
        self.options.validate(self.steps.len())?;
        if serde_json::to_vec(self)
            .map_err(|_| "Invalid scenario")?
            .len()
            > MAX_SCENARIO_BYTES
        {
            return Err("Scenario definitions exceed 512 KiB".into());
        }
        let mut ids = HashSet::new();
        let mut scopes = std::collections::HashMap::new();
        let mut closed = HashSet::new();
        for step in &self.steps {
            if !ids.insert(step.id) {
                return Err("Duplicate scenario step ID".into());
            }
            match &step.source {
                ScenarioSource::PlcRead(input)=>{input.validate()?;if step.action!=StepAction::IndustrialRead{return Err("PLC scenario inputs are read-only".into());}},
                ScenarioSource::ModbusRead(input) => { input.validate()?; if !matches!(step.action,StepAction::IndustrialRead|StepAction::ModbusWriteReadback{..}) { return Err("Modbus input requires read or explicitly authorized write/readback".into()); } }
                ScenarioSource::OpcUa(input) => { input.validate()?; if !matches!(step.action,StepAction::IndustrialRead|StepAction::OpcUaNotifications {..}) {return Err("OPC UA input requires a read or notification action".into());} }
                ScenarioSource::SavedRequest(_) if matches!(step.action,StepAction::IndustrialRead|StepAction::OpcUaNotifications {..}|StepAction::ModbusWriteReadback{..})=>return Err("Industrial actions require an explicit industrial input".into()),
                _=>{}
            }
            if matches!(step.action,StepAction::OpcUaNotifications {observations} if !(1..=100).contains(&observations)) {return Err("OPC UA observations must be 1-100".into());}
            crate::catalog::validate_name(&step.name).map_err(|_| "Invalid step name")?;
            if let StepAction::MqttCommand(reply) = &step.action {
                reply.validate()?;
            }
            match &step.action {
                StepAction::ModbusWriteReadback { value } => {
                    let ScenarioSource::ModbusRead(input)=&step.source else {return Err("Write/readback requires a Modbus input".into());};
                    if input.transport == crate::request::industrial::ModbusTransport::Rtu { return Err("RTU scenario inputs are read-only; write/readback is not qualified".into()); }
                    if self.options.iterations!=1 || !self.options.stop_on_failure || value.len()>8192
                        || serde_json::from_str::<serde_json::Value>(value).is_err()
                        || [&input.host,&input.point.target,&input.point.scale,&input.point.offset,value].iter().any(|v|v.contains("{{")||v.contains("<<"))
                    {return Err("Writes require literal targets/raw JSON values, one iteration and Stop on failure".into());}
                }
                StepAction::TcpExchange { reply } | StepAction::SerialExchange { reply } => reply.validate()?,
                StepAction::GrpcInputStream {messages,responses} => {
                    if messages.len()>99 || !(1..=100).contains(responses) || messages.iter().map(String::len).sum::<usize>()>256*1024 || messages.iter().any(|m| m.contains("{{") || m.contains("<<") || serde_json::from_str::<serde_json::Value>(m).is_err()) {return Err("Use up to 99 additional literal JSON inputs (256 KiB) and 1-100 replies; templates belong in the saved initial message".into());}
                    if step.rules.assertions.iter().any(|r|matches!(r,Assertion::Status{..})){return Err("Stream reply prefixes use message checks, not final status assertions".into());}
                }
                StepAction::CoapExchange { code } => {
                    let bytes = code.as_bytes();
                    if bytes.len() != 4 || !matches!(bytes[0], b'2' | b'4' | b'5')
                        || bytes[1] != b'.' || !bytes[2..].iter().all(u8::is_ascii_digit)
                        || code[2..].parse::<u8>().unwrap_or(255) > 31
                    {
                        return Err("Use an explicit CoAP reply code such as 2.05 or 4.04".into());
                    }
                }
                StepAction::GraphqlSubscription { messages } | StepAction::GrpcServerStream { messages } => {
                    if !(1..=100).contains(messages) {
                        return Err("Finite stream message count must be 1-100".into());
                    }
                    if step.rules.assertions.iter().any(|rule| matches!(rule, Assertion::Status { .. })) {
                        return Err("Finite prefixes have no final transport status; use message checks".into());
                    }
                }
                StepAction::SocketIoAck { timeout_ms } if !(1..=30000).contains(timeout_ms) => {
                    return Err("Socket.IO ACK timeout must be 1-30000 ms".into())
                }
                StepAction::SocketIoEvent(reply) => {
                    if reply.event.trim().is_empty()
                        || reply.event.len() > 128
                        || reply.event.chars().any(char::is_control)
                        || reply.event.contains("{{")
                        || reply.event.contains("<<")
                    {
                        return Err(
                            "Use a literal Socket.IO reply event name of 1-128 bytes".into()
                        );
                    }
                    for pointer in [&reply.command_pointer, &reply.reply_pointer] {
                        StepRules {
                            assertions: vec![Assertion::Exists {
                                pointer: pointer.clone(),
                            }],
                            extractors: vec![],
                        }
                        .validate()?;
                    }
                }
                StepAction::SseListen(listen) => {
                    validate_variable_name(&listen.scope)?;
                    if !(100..=300000).contains(&listen.lifetime_ms)
                        || scopes.len() >= 4
                        || scopes
                            .insert(listen.scope.clone(), step.execution_input_id())
                            .is_some()
                    {
                        return Err("Use at most four uniquely named listeners with a 100-300000 ms lifetime".into());
                    }
                    if !step.rules.is_empty() {
                        return Err("Put business checks on Await event, not Listen".into());
                    }
                }
                StepAction::AwaitEvent(event) => {
                    validate_variable_name(&event.variable)?;
                    StepRules {
                        assertions: vec![Assertion::Exists {
                            pointer: event.pointer.clone(),
                        }],
                        extractors: vec![],
                    }
                    .validate()?;
                    if scopes.get(&event.scope) != Some(&step.execution_input_id())
                        || closed.contains(&event.scope)
                    {
                        return Err("Await needs an earlier open listener referencing the same saved request".into());
                    }
                }
                StepAction::CloseListener { scope } => {
                    validate_variable_name(scope)?;
                    if scopes.get(scope) != Some(&step.execution_input_id())
                        || !closed.insert(scope.clone())
                        || !step.rules.is_empty()
                    {
                        return Err(
                            "Close needs an earlier open listener and no business rules".into()
                        );
                    }
                }
                _ => {}
            }
            step.rules.validate()?;
            if step
                .rules
                .extractors
                .iter()
                .any(|e| reserved_variable(&e.variable))
            {
                return Err("The run correlation variable is read-only".into());
            }
            if step.rules.assertions.iter().any(|rule| {
                matches!(
                    rule,
                    Assertion::WebsocketEcho | Assertion::MqttPublish | Assertion::MqttRoundTrip
                )
            }) {
                return Err(
                    "Choose the execution action separately from business assertions".into(),
                );
            }
            validate_bindings(&step.bindings)?;
        }
        Ok(())
    }
}
