//! Side-effect-free workflow validation shared by authoring, inspection and hosts.
use super::{RunPlan, RunProtocol};
use crate::{
    authentication::AuthenticationSession,
    environment::{DynamicValues, TemplateContext},
};
use rustman_domain::{
    authentication::SessionAuthorization,
    request::{
        Authorization, HttpBody, InputRow, PartValue, ProtocolDefinition, RequestDefinition,
    },
    runner_rules::{Assertion, StepRules},
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RequirementKind {
    Variable,
    ApiKey,
    Authentication,
    TlsProfile,
    Proxy,
    LocalFile,
    ExcludedAuthentication,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InputRequirement {
    pub step: usize,
    pub field: String,
    pub kind: RequirementKind,
    pub binding: Option<String>,
    /// Scripts can supply variables dynamically; these are not statically required.
    pub required: bool,
}
impl InputRequirement {
    pub fn description(&self) -> String {
        format!(
            "Step {} / {}: {:?}{}{}",
            self.step,
            self.field,
            self.kind,
            self.binding
                .as_ref()
                .map(|v| format!(" ({v})"))
                .unwrap_or_default(),
            if self.required {
                ""
            } else {
                " [script-dependent]"
            }
        )
    }
}
pub fn validate_rules(protocol: RunProtocol, rules: &StepRules) -> Result<(), String> {
    rules.validate()?;
    let echoes = rules
        .assertions
        .iter()
        .filter(|a| matches!(a, Assertion::WebsocketEcho))
        .count();
    if (protocol == RunProtocol::WebSocket && echoes != 1)
        || (protocol != RunProtocol::WebSocket && echoes != 0)
    {
        return Err("WebSocket scenarios require exactly one WebSocket echo assertion; other protocols cannot use it".into());
    }
    let mqtt = rules.assertions.iter().filter(|a| matches!(a, Assertion::MqttPublish | Assertion::MqttRoundTrip)).count();
    if (protocol == RunProtocol::Mqtt && mqtt != 1) || (protocol != RunProtocol::Mqtt && mqtt != 0) {
        return Err("MQTT scenarios require exactly one MQTT Publish or MQTT Round Trip rule; other protocols cannot use them".into());
    }
    if rules.assertions.contains(&Assertion::MqttPublish)
        && (!rules.extractors.is_empty() || rules.assertions.iter().any(Assertion::requires_body)) {
        return Err("MQTT body rules require a Round Trip with a received message".into());
    }
    for (index, assertion) in rules.assertions.iter().enumerate() {
        if matches!(assertion, Assertion::Bytes { .. }) && !matches!(protocol, RunProtocol::WebSocket | RunProtocol::Mqtt | RunProtocol::Serial | RunProtocol::Tcp | RunProtocol::Udp | RunProtocol::Coap) {
            return Err("Byte assertions require original WebSocket or MQTT message bytes".into());
        }
        if let Assertion::Status { code } = assertion {
            let valid = match protocol {
                RunProtocol::Redis | RunProtocol::Nats => false,
                RunProtocol::Grpc => *code <= 16,
                RunProtocol::WebSocket | RunProtocol::Mqtt | RunProtocol::Sse | RunProtocol::SocketIo | RunProtocol::Industrial | RunProtocol::Serial | RunProtocol::Tcp | RunProtocol::Udp | RunProtocol::Coap => false,
                _ => (100..=599).contains(code),
            };
            if !valid {
                return Err(format!(
                    "Assertion {} / status: {} expects {}",
                    index + 1,
                    protocol.label(),
                    if protocol == RunProtocol::Grpc {
                        "0-16"
                    } else {
                        "100-599"
                    }
                ));
            }
        }
    }
    Ok(())
}

pub fn external_requirements(definition: &RequestDefinition, step: usize) -> Vec<InputRequirement> {
    let mut needs = Vec::new();
    let mut add = |kind, field: &str, binding| {
        needs.push(InputRequirement {
            step,
            field: field.into(),
            kind,
            binding,
            required: true,
        })
    };
    match definition.protocol.session_authorization() {
        Some(SessionAuthorization::ApiKey(_)) => add(
            RequirementKind::ApiKey,
            "authentication",
            Some(format!("step_{step}_api_key")),
        ),
        Some(SessionAuthorization::OAuth(_)) => {
            add(RequirementKind::Authentication, "authentication", None)
        }
        None => {}
    }
    let (tls, proxy) = match &definition.protocol {
        ProtocolDefinition::Http(h) => {
            if matches!(h.body, HttpBody::File { .. })
                || matches!(&h.body,HttpBody::Multipart{parts} if parts.iter().any(|p|p.enabled && matches!(p.value,PartValue::File{..} | PartValue::NamedFile{..})))
            {
                add(RequirementKind::LocalFile, "local file body", None);
            }
            (h.tls_profile.is_some(), h.policy.use_workspace_proxy)
        }
        ProtocolDefinition::Mqtt(m) => {
            if m.password.value().is_none() {
                add(RequirementKind::Authentication, "MQTT credential unavailable", None);
            }
            (m.tls_profile.is_some(), false)
        }
        other => other
            .http_security()
            .map(|s| (s.tls_profile.is_some(), s.use_workspace_proxy))
            .unwrap_or_default(),
    };
    if tls {
        add(RequirementKind::TlsProfile, "tls", None);
    }
    if proxy {
        add(RequirementKind::Proxy, "proxy", None);
    }
    needs
}

fn fields(definition: &RequestDefinition) -> Vec<(&'static str, &str)> {
    fn rows<'a>(out: &mut Vec<(&'static str, &'a str)>, label: &'static str, rows: &'a [InputRow]) {
        for row in rows.iter().filter(|r| r.enabled) {
            out.push((label, &row.key));
            out.push((label, &row.value));
        }
    }
    let mut out = vec![];
    match &definition.protocol {
        ProtocolDefinition::Redis(_) | ProtocolDefinition::Nats(_) => {},
        ProtocolDefinition::Serial(input) => out.extend([("serial device",input.port.device.as_str()),("payload",input.payload.as_str())]),
        ProtocolDefinition::Tcp(input) | ProtocolDefinition::Udp(input) => out.extend([("address",input.address.as_str()),("bind",input.bind.as_str()),("timeout",input.timeout_ms.as_str()),("payload",input.payload.as_str())]),
        ProtocolDefinition::Coap(input) => { out.push(("CoAP URL", input.url.as_str())); if let Ok(text) = std::str::from_utf8(&input.payload) { out.push(("CoAP payload", text)); } }
        ProtocolDefinition::Industrial(input) => match input {
            rustman_domain::request::IndustrialInput::Modbus(i) => out.extend([("endpoint",if i.transport == rustman_domain::request::industrial::ModbusTransport::Rtu {i.serial.device.as_str()}else{i.host.as_str()}),("target",i.point.target.as_str()),("scale",i.point.scale.as_str()),("offset",i.point.offset.as_str())]),
            rustman_domain::request::IndustrialInput::Plc(i) => {out.extend([("host",i.host.as_str()),("target",i.target.as_str())]);out.extend(i.options.values().map(|v|("PLC option",v.as_str())));},
            rustman_domain::request::IndustrialInput::OpcUa(i) => {out.extend([("host",i.host.as_str()),("endpoint path",i.endpoint_path.as_str())]);out.extend(i.nodes.iter().map(|n|("node",n.as_str()))); out.extend([("OPC UA PKI directory",i.security.pki_dir.as_str()),("OPC UA certificate",i.security.certificate_path.as_str()),("OPC UA private key path",i.security.private_key_path.as_str())]);}
        },
        ProtocolDefinition::Http(h) => {
            out.push(("url", h.url.as_str()));
            rows(&mut out, "parameters", &h.parameters);
            rows(&mut out, "headers", &h.headers);
            match &h.body {
                HttpBody::Text { content, .. } => out.push(("body", content)),
                HttpBody::Form { rows: r } => rows(&mut out, "body", r),
                HttpBody::Multipart { parts } => {
                    for p in parts.iter().filter(|p| p.enabled) {
                        out.push(("body", &p.name));
                        if let PartValue::Text { content } = &p.value {
                            out.push(("body", content));
                        }
                    }
                }
                _ => {}
            }
            match &h.auth {
                Authorization::Basic { username, password } => {
                    out.push(("authentication", username));
                    out.push(("authentication", password));
                }
                Authorization::Bearer { token } => out.push(("authentication", token)),
                _ => {}
            }
        }
        ProtocolDefinition::SocketIo(s) => {
            out.extend([("url",s.url.as_str()),("path",s.path.as_str()),("event",s.event.as_str()),("payload",s.message.as_str()),("namespace auth",s.namespace_auth.as_str())]);
            if s.auth_enabled {out.push(("authentication",s.auth_token.value().unwrap_or_default()));}
        }
        ProtocolDefinition::Sse(s) => {
            out.extend([("url", s.url.as_str()), ("event type", s.event_type.as_str())]);
            rows(&mut out,"headers", &s.options.headers);
            if s.options.auth.enabled {
                out.extend([("authentication",s.options.auth.username.as_str()),("authentication",s.options.auth.password.value().unwrap_or_default()),("authentication",s.options.auth.token.value().unwrap_or_default())]);
            }
        }
        ProtocolDefinition::Mqtt(m) => {
            out.extend([("url", m.url.as_str()), ("username", &m.username),
                ("password", m.password.value().unwrap_or_default()),
                ("keep alive", &m.keep_alive), ("publish topic", &m.publish.topic),
                ("publish payload", &m.publish.message)]);
        }
        ProtocolDefinition::Websocket(w) => {
            out.push(("url", w.url.as_str()));
            rows(&mut out, "parameters", &w.parameters);
            rows(&mut out, "headers", &w.headers);
            for protocol in w.subprotocols.iter().filter(|p| p.enabled) {
                out.push(("subprotocol", &protocol.value));
            }
            if let rustman_domain::request::WebSocketPayload::Text { content } = &w.payload {
                out.push(("payload", content));
            }
            if w.security.authentication.is_none() {
                match &w.auth {
                    Authorization::Basic { username, password } => {
                        out.push(("authentication", username));
                        out.push(("authentication", password));
                    }
                    Authorization::Bearer { token } => out.push(("authentication", token)),
                    _ => {}
                }
            }
        }
        ProtocolDefinition::Graphql(g) => {
            out.extend([
                ("url", g.url.as_str()),
                ("query", &g.query),
                ("variables", &g.variables),
            ]);
            rows(&mut out, "headers", &g.headers);
            if g.auth.enabled {
                out.extend([
                    ("authentication", g.auth.username.as_str()),
                    (
                        "authentication",
                        g.auth.password.value().unwrap_or_default(),
                    ),
                    ("authentication", g.auth.token.value().unwrap_or_default()),
                ]);
            }
        }
        ProtocolDefinition::Grpc(g) => {
            out.extend([("endpoint", g.endpoint.as_str()), ("message", &g.message)]);
            rows(&mut out, "metadata", &g.metadata);
        }
    }
    let api_key = match &definition.protocol {
        ProtocolDefinition::Http(h) => match &h.auth {
            Authorization::ApiKey(key) => Some(key),
            _ => None,
        },
        protocol => match protocol
            .http_security()
            .and_then(|s| s.authentication.as_ref())
        {
            Some(SessionAuthorization::ApiKey(key)) => Some(key),
            _ => None,
        },
    };
    if let Some(key) = api_key {
        out.push(("API key name", &key.key));
    }
    out
}

impl RunPlan {
    pub fn input_requirements(&self) -> Result<Vec<InputRequirement>, String> {
        self.input_requirements_with_bindings(&[])
    }
    pub(super) fn input_requirements_with_bindings(
        &self,
        steps: &[super::scenario::ScenarioStep],
    ) -> Result<Vec<InputRequirement>, String> {
        let variables = self
            .environment
            .as_ref()
            .map(|e| e.value.entries.as_slice())
            .unwrap_or(&[]);
        let mut available = variables
            .iter()
            .filter(|r| r.enabled)
            .map(|r| (r.key.clone(), r.value.clone()))
            .collect::<Vec<_>>();
        available.extend(
            self.fixtures
                .iter()
                .map(|f| (f.variable.clone(), "fixture-endpoint".into())),
        );
        let mut requirements = vec![];
        let mut script_dependent = false;
        let mut credentials = std::collections::HashMap::new();
        for (i, request) in self.requests.iter().enumerate() {
            let step = i + 1;
            // Scenario bindings read run scope before this request's scripts run,
            // including bindings that no request field happens to reference.
            if let Some(authored) = steps.get(i) {
                for binding in &authored.bindings {
                    if let super::scenario::BindingSource::Variable(name) = &binding.source {
                        if !available.iter().any(|(key, _)| key == name) {
                            requirements.push(InputRequirement {
                                step,
                                field: "scenario binding".into(),
                                kind: RequirementKind::Variable,
                                binding: Some(name.clone()),
                                required: !script_dependent,
                            });
                        }
                    }
                }
            }
            validate_rules(
                super::protocols::protocol_kind(&request.definition),
                &request.rules,
            )
            .map_err(|e| format!("Step {step}: {e}"))?;
            if let ProtocolDefinition::Http(h) = &request.definition.protocol {
                script_dependent |= h
                    .scripts
                    .before
                    .as_ref()
                    .is_some_and(|s| !s.trim().is_empty());
            }
            let context = TemplateContext::capture(
                available.iter().map(|(k, v)| (k.as_str(), v.as_str())),
                DynamicValues {
                    now: "dynamic".into(),
                    timestamp: "dynamic".into(),
                    uuid_v4: "dynamic".into(),
                    uuid_v7: "dynamic".into(),
                },
            )
            .with_precedence(
                request
                    .definition
                    .variables
                    .iter()
                    .filter(|r| r.enabled)
                    .map(|r| (r.key.as_str(), r.value.as_str())),
            );
            for (field, value) in fields(&request.definition) {
                let missing = context.unresolved_variables(value).map_err(|_| {
                    format!("Step {step} / {field}: recursive or excessive template expansion")
                })?;
                for name in missing {
                    if name.len() > 128 || name.chars().any(char::is_control) {
                        return Err(format!(
                            "Step {step} / {field}: runtime variable name exceeds limits"
                        ));
                    }

                    if !requirements.iter().any(|r: &InputRequirement| {
                        r.step == step && r.field == field && r.binding.as_ref() == Some(&name)
                    }) {
                        requirements.push(InputRequirement {
                            step,
                            field: field.into(),
                            kind: RequirementKind::Variable,
                            binding: Some(name),
                            required: !script_dependent,
                        });
                    }
                }
            }
            for assertion in &request.rules.assertions {
                if let Assertion::EqualsVariable { variable, .. } = assertion {
                    if !available.iter().any(|(key, _)| key == variable) {
                        requirements.push(InputRequirement {
                            step, field: "assertion variable".into(), kind: RequirementKind::Variable,
                            binding: Some(variable.clone()), required: !script_dependent,
                        });
                    }
                }
            }
            let mut external = external_requirements(&request.definition, step);
            if let Some(SessionAuthorization::ApiKey(key)) =
                request.definition.protocol.session_authorization()
            {
                let name = credentials
                    .entry(key.credential)
                    .or_insert_with(|| format!("step_{step}_api_key"));
                for need in &mut external {
                    if need.kind == RequirementKind::ApiKey {
                        need.binding = Some(name.clone());
                    }
                }
            }
            requirements.extend(external);
            for extractor in &request.rules.extractors {
                available.insert(0, (extractor.variable.clone(), "extracted".into()));
            }
            if let ProtocolDefinition::Http(h) = &request.definition.protocol {
                script_dependent |= h
                    .scripts
                    .after
                    .as_ref()
                    .is_some_and(|s| !s.trim().is_empty());
            }
        }
        if requirements.len() > 512 {
            return Err("Workflow has more than 512 external requirements".into());
        }
        Ok(requirements)
    }
    pub fn missing_inputs(
        &self,
        session: &AuthenticationSession,
        isolated: bool,
    ) -> Result<Vec<InputRequirement>, String> {
        self.missing_inputs_with_bindings(session, isolated, &[])
    }
    pub(super) fn missing_inputs_with_bindings(
        &self,
        session: &AuthenticationSession,
        isolated: bool,
        steps: &[super::scenario::ScenarioStep],
    ) -> Result<Vec<InputRequirement>, String> {
        Ok(self
            .input_requirements_with_bindings(steps)?
            .into_iter()
            .filter(|r| match r.kind {
                RequirementKind::Variable => r.required,
                RequirementKind::ApiKey => match self.requests[r.step - 1]
                    .definition
                    .protocol
                    .session_authorization()
                {
                    Some(SessionAuthorization::ApiKey(key)) => !session.api_key_available(&key),
                    _ => true,
                },
                _ => isolated,
            })
            .collect())
    }
    /// Editable run-local inputs, including script-dependent variables and available keys.
    pub fn runtime_input_requirements(
        &self,
        session: &AuthenticationSession,
    ) -> Result<Vec<InputRequirement>, String> {
        self.runtime_input_requirements_with_bindings(session, &[])
    }
    pub(super) fn runtime_input_requirements_with_bindings(
        &self,
        session: &AuthenticationSession,
        steps: &[super::scenario::ScenarioStep],
    ) -> Result<Vec<InputRequirement>, String> {
        let missing = self.missing_inputs_with_bindings(session, false, steps)?;
        Ok(self.input_requirements_with_bindings(steps)?.into_iter()
            .filter(|r| matches!(r.kind, RequirementKind::Variable | RequirementKind::ApiKey))
            .map(|mut requirement| {
                if requirement.kind == RequirementKind::ApiKey && !missing.contains(&requirement) {
                    requirement.required = false;
                }
                requirement
            }).collect())
    }
    pub fn check_inputs(
        &self,
        session: &AuthenticationSession,
        isolated: bool,
    ) -> Result<(), String> {
        self.check_inputs_with_bindings(session, isolated, &[])
    }
    pub(super) fn check_inputs_with_bindings(
        &self,
        session: &AuthenticationSession,
        isolated: bool,
        steps: &[super::scenario::ScenarioStep],
    ) -> Result<(), String> {
        if !self.dataset.is_empty() {
            self.validate_dataset_scopes()?;
            let mut candidate = self.clone();
            candidate.dataset.clear();
            for (index, row) in self.dataset.iter().enumerate() {
                candidate.environment = self.environment.clone();
                super::rules::merge_extracted(
                    &mut candidate.environment,
                    self.workspace,
                    row.variables
                        .iter()
                        .map(|v| (v.name.clone(), v.value.clone()))
                        .collect(),
                    &mut Default::default(),
                )
                .map_err(|_| "Dataset variable limit exceeded")?;
                candidate.check_inputs_with_bindings(session, isolated, steps).map_err(|_| {
                    format!(
                        "Dataset row {} fails preflight; provide every required binding",
                        index + 1
                    )
                })?;
            }
            return Ok(());
        }
        if let Some(requirement) = self.missing_inputs_with_bindings(session, isolated, steps)?.first() {
            return Err(format!(
                "{}; supply explicit runtime input before running",
                requirement.description()
            ));
        }
        Ok(())
    }
}
