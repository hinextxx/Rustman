//! Finite MQTT scenarios over isolated runtime ports, never interactive sessions.
use super::{HttpRunnerExecutor, RunProtocol, RunRequest, StepCompletion, StepStatus};
use crate::environment::TemplateContext;
use rustman_domain::{
    request::{MqttDefinition, ProtocolDefinition},
    runner_rules::Assertion,
};
use rustman_protocol_api::*;
use std::sync::{Arc, Mutex};
use tokio_util::sync::CancellationToken;

const MAX_EVENTS: usize = 256;
const MAX_RECEIVED_BYTES: usize = 1024 * 1024;

pub struct MqttScenarioSession {
    pub commands: Arc<dyn ProtocolCommandPort>,
    pub events: Box<dyn ProtocolEventSource>,
}

pub trait MqttScenarioTransport: Send + Sync {
    /// Validate with the actual adapter before opening a connection.
    fn validate(
        &self,
        config: &ProtocolConfig,
        operation: &ProtocolOperation,
    ) -> Result<(), ProtocolError>;
    fn open(&self) -> MqttScenarioSession;
}

pub struct MqttRunner {
    transport: Arc<dyn MqttScenarioTransport>,
    active: Mutex<Option<Arc<dyn ProtocolCommandPort>>>,
}

impl MqttRunner {
    pub fn new(transport: Arc<dyn MqttScenarioTransport>) -> Self {
        Self {
            transport,
            active: Mutex::new(None),
        }
    }

    pub async fn finish_step(&self) -> Result<(), &'static str> {
        let commands = self
            .active
            .lock()
            .map_err(|_| "MQTT cleanup state unavailable")?
            .clone();
        if let Some(commands) = commands {
            match tokio::time::timeout(std::time::Duration::from_secs(5), commands.shutdown()).await
            {
                Ok(Ok(())) => {
                    self.active
                        .lock()
                        .map_err(|_| "MQTT cleanup state unavailable")?
                        .take();
                }
                _ => return Err("MQTT shutdown was not acknowledged; run stopped"),
            }
        }
        Ok(())
    }

    pub(super) async fn execute(
        &self,
        request: &RunRequest,
        context: TemplateContext,
        http: &HttpRunnerExecutor,
        cancellation: CancellationToken,
    ) -> StepCompletion {
        self.exchange(request, context, http, None, cancellation)
            .await
    }

    pub(super) async fn execute_command(
        &self,
        request: &RunRequest,
        context: TemplateContext,
        http: &HttpRunnerExecutor,
        reply: &rustman_domain::scenario::MqttReply,
        correlation: &str,
        cancellation: CancellationToken,
    ) -> StepCompletion {
        self.exchange(
            request,
            context,
            http,
            Some((reply, correlation)),
            cancellation,
        )
        .await
    }

    async fn exchange(
        &self,
        request: &RunRequest,
        context: TemplateContext,
        http: &HttpRunnerExecutor,
        reply: Option<(&rustman_domain::scenario::MqttReply, &str)>,
        cancellation: CancellationToken,
    ) -> StepCompletion {
        let mut result = StepCompletion::failed(RunProtocol::Mqtt, "MQTT preparation failed");
        if super::preflight::validate_rules(RunProtocol::Mqtt, &request.rules).is_err() {
            result.detail = "Choose exactly one MQTT Publish or Round Trip rule";
            return result;
        }
        let ProtocolDefinition::Mqtt(input) = &request.definition.protocol else {
            return result;
        };
        let prepared = prepare(input, &context, http).await;
        let (config, operation) = match prepared {
            Ok(value) => value,
            Err(reason) => {
                result.detail = reason;
                return result;
            }
        };
        if self.transport.validate(&config, &operation).is_err() {
            result.detail = "Invalid MQTT endpoint, TLS configuration or publish operation";
            return result;
        }
        if cancellation.is_cancelled() {
            result.status = StepStatus::Canceled;
            result.detail = "MQTT scenario canceled before connection";
            return result;
        }
        let ProtocolOperation::MqttPublish {
            topic,
            payload,
            qos,
            ..
        } = &operation
        else {
            return result;
        };
        let round_trip = request.rules.assertions.contains(&Assertion::MqttRoundTrip);
        let reply_topic = if let Some((reply, correlation)) = reply {
            if reply.validate().is_err() || input.publish.retain || !round_trip {
                result.detail =
                    "MQTT command requires a valid reply definition and a non-retained publish";
                return result;
            }
            let resolved = context.resolve(reply.topic.trim()).unwrap_or_default();
            if resolved == *topic || !json_correlation(payload, &reply.command_pointer, correlation)
            {
                result.detail = "MQTT command needs a distinct reply topic and the generated correlation in its JSON payload";
                return result;
            }
            if self
                .transport
                .validate(
                    &config,
                    &ProtocolOperation::MqttSubscribe {
                        topic: resolved.clone(),
                        qos: *qos,
                    },
                )
                .is_err()
            {
                result.detail = "MQTT reply subscription is invalid";
                return result;
            }
            resolved
        } else {
            topic.clone()
        };
        let MqttScenarioSession {
            commands,
            mut events,
        } = {
            let Ok(mut active) = self.active.lock() else {
                return result;
            };
            if active.is_some() {
                result.detail = "Previous MQTT step has not been closed";
                return result;
            }
            let session = self.transport.open();
            // Retain the cleanup port even when Stop/deadline drops execute.
            *active = Some(session.commands.clone());
            session
        };
        let session_id = SessionId::new("runner-mqtt").expect("static session ID");
        if commands
            .send(ProtocolCommand::Connect {
                session_id: session_id.clone(),
                config,
            })
            .is_err()
        {
            result.detail = "MQTT connection could not start";
            return result;
        }
        let mut started = false;
        let mut action = if round_trip {
            MqttAction::Subscribe
        } else {
            MqttAction::Publish
        };
        let mut execution_id = ExecutionId::new();
        let mut confirmed = false;
        let mut completed = false;
        let mut matched = false;
        let mut response = Vec::new();
        let mut received = 0usize;
        for _ in 0..MAX_EVENTS {
            let event = tokio::select! {
                biased;
                () = cancellation.cancelled() => {
                    result.status = StepStatus::Canceled;
                    result.detail = "MQTT scenario canceled; remote publish outcome may be unknown";
                    return result;
                }
                value = events.recv() => value,
            };
            let event = match event {
                Some(ProtocolEvent::ExecutionEvent {
                    execution_id: id,
                    event,
                }) if id == execution_id => *event,
                Some(ProtocolEvent::ExecutionEvent { .. }) => continue,
                Some(event) => event,
                None => {
                    result.detail = "MQTT event stream closed before completion";
                    return result;
                }
            };
            match event {
                ProtocolEvent::ConnectionStateChanged {
                    session_id: id,
                    state: ConnectionState::Connected,
                    ..
                } if id == session_id && !started => {
                    let operation = if round_trip {
                        ProtocolOperation::MqttSubscribe {
                            topic: reply_topic.clone(),
                            qos: *qos,
                        }
                    } else {
                        operation.clone()
                    };
                    if commands
                        .send(ProtocolCommand::Execute {
                            session_id: session_id.clone(),
                            execution_id,
                            operation,
                        })
                        .is_err()
                    {
                        result.detail = "MQTT operation admission failed";
                        return result;
                    }
                    started = true;
                }
                ProtocolEvent::MqttConfirmed {
                    session_id: id,
                    action: received_action,
                    topic: destination,
                    confirmation,
                } if id == session_id
                    && started
                    && received_action == action
                    && destination
                        == if action == MqttAction::Subscribe {
                            reply_topic.as_str()
                        } else {
                            topic.as_str()
                        } =>
                {
                    confirmed = match confirmation {
                        MqttConfirmation::Transmitted
                            if action == MqttAction::Publish && *qos == MqttQos::AtMostOnce =>
                        {
                            true
                        }
                        MqttConfirmation::Acknowledged {
                            granted_qos: Some(_),
                        } if action == MqttAction::Subscribe => true,
                        MqttConfirmation::Acknowledged { granted_qos: None }
                            if action == MqttAction::Publish && *qos != MqttQos::AtMostOnce =>
                        {
                            true
                        }
                        MqttConfirmation::TimedOut => {
                            result.status = StepStatus::TimedOut;
                            result.detail =
                                "MQTT acknowledgement timed out; remote outcome unknown";
                            return result;
                        }
                        MqttConfirmation::Rejected => {
                            result.detail = "MQTT subscription rejected by broker";
                            return result;
                        }
                        _ => {
                            result.detail = "MQTT operation interrupted or confirmation invalid";
                            return result;
                        }
                    };
                }
                ProtocolEvent::ExecutionFinished {
                    session_id: id,
                    execution_id: exec,
                    outcome,
                    ..
                } if id == session_id && exec == execution_id => {
                    if outcome != ExecutionOutcome::Completed {
                        result.detail = "MQTT operation failed; remote outcome may be unknown";
                        return result;
                    }
                    completed = true;
                }
                ProtocolEvent::MqttMessageReceived {
                    session_id: id,
                    topic: destination,
                    payload: bytes,
                    metadata,
                } if id == session_id => {
                    received = received.saturating_add(bytes.len());
                    if received > MAX_RECEIVED_BYTES {
                        result.detail = "MQTT received payload budget exceeded";
                        return result;
                    }
                    let candidate = round_trip
                        && started
                        && action == MqttAction::Publish
                        && !metadata.retain
                        && destination == reply_topic
                        && reply.map_or_else(
                            || bytes == *payload,
                            |(reply, correlation)| {
                                json_correlation(&bytes, &reply.reply_pointer, correlation)
                            },
                        );
                    if candidate && !matched {
                        response = bytes;
                        matched = true;
                    }
                }
                ProtocolEvent::Error { .. } => {
                    result.detail = "MQTT connection or transport failed; no retry performed";
                    return result;
                }
                ProtocolEvent::ConnectionStateChanged {
                    session_id: id,
                    state: ConnectionState::Disconnected | ConnectionState::Reconnecting,
                    ..
                } if id == session_id => {
                    result.detail = "MQTT disconnected before scenario completion";
                    return result;
                }
                _ => {}
            }
            if confirmed && completed {
                if action == MqttAction::Subscribe {
                    execution_id = ExecutionId::new();
                    if commands
                        .send(ProtocolCommand::Execute {
                            session_id: session_id.clone(),
                            execution_id,
                            operation: operation.clone(),
                        })
                        .is_err()
                    {
                        result.detail = "MQTT publish admission failed after subscription";
                        return result;
                    }
                    action = MqttAction::Publish;
                    confirmed = false;
                    completed = false;
                } else if !round_trip || matched {
                    result.status = StepStatus::Passed;
                    super::rules::apply_bytes(
                        &mut result,
                        if round_trip { &response } else { payload },
                        &request.rules,
                    );
                    if result.status == StepStatus::Passed {
                        result.detail = if reply.is_some() {
                            "MQTT correlated non-retained business reply passed checks"
                        } else if round_trip {
                            "MQTT topic and payload matched a non-retained received message"
                        } else if *qos == MqttQos::AtMostOnce {
                            "MQTT QoS 0 transmitted; no broker acknowledgement"
                        } else {
                            "MQTT broker confirmed publish; subscriber delivery not verified"
                        };
                    }
                    return result;
                }
            }
        }
        result.detail = "MQTT event budget exceeded";
        result
    }
}

fn json_correlation(bytes: &[u8], pointer: &str, expected: &str) -> bool {
    serde_json::from_slice::<serde_json::Value>(bytes)
        .ok()
        .and_then(|value| {
            value
                .pointer(pointer)
                .and_then(serde_json::Value::as_str)
                .map(|value| value == expected)
        })
        .unwrap_or(false)
}

pub(super) fn request_support(input: &MqttDefinition) -> Result<(), &'static str> {
    if input.url.trim().is_empty() || input.publish.topic.trim().is_empty() {
        return Err("Save an MQTT endpoint and explicit publish topic first");
    }
    if !input.last_will.topic.is_empty() || !input.last_will.message.is_empty() {
        return Err("MQTT Runner does not support Last Will; use a request without a will");
    }
    Ok(())
}

async fn prepare(
    input: &MqttDefinition,
    context: &TemplateContext,
    http: &HttpRunnerExecutor,
) -> Result<(ProtocolConfig, ProtocolOperation), &'static str> {
    request_support(input)?;
    let resolve = |value: &str| {
        context
            .resolve(value)
            .map_err(|_| "MQTT variable resolution failed")
    };
    let url = resolve(input.url.trim())?;
    let endpoint = endpoint::parse_network_endpoint(
        "MQTT",
        &url,
        &["mqtt", "mqtts", "tcp", "ssl", "ws", "wss"],
    )
    .map_err(|_| "Invalid MQTT endpoint")?;
    // Upstream TCP URL options can override identity/session policy. Finite
    // workflows admit explicit fields only; WebSocket paths remain supported.
    if endpoint.query().is_some()
        || endpoint.fragment().is_some()
        || !endpoint.username().is_empty()
        || endpoint.password().is_some()
    {
        return Err("MQTT Runner URLs cannot contain credentials, queries or fragments; use explicit fields");
    }
    let keep_alive = resolve(&input.keep_alive)?;
    let keep_alive_secs = if keep_alive.trim().is_empty() {
        60
    } else {
        keep_alive
            .trim()
            .parse::<u64>()
            .map_err(|_| "Invalid MQTT keep alive")?
    };
    if !(1..=65535).contains(&keep_alive_secs) {
        return Err("MQTT keep alive must be 1-65535 seconds");
    }
    let topic = resolve(input.publish.topic.trim())?.trim().to_string();
    let payload =
        crate::payloads::prepare(input.publish_encoding, &resolve(&input.publish.message)?)
            .map_err(|_| "Invalid MQTT payload or payload exceeds 256 KiB")?;
    let tls = if let Some(selection) = &input.tls_profile {
        Some(
            crate::tls::prepare_tls(selection, &url, &http.preparation, http.artifacts.as_ref())
                .await
                .map_err(|_| "MQTT TLS profile is unavailable or does not match endpoint scope")?,
        )
    } else {
        None
    };
    let identity = ExecutionId::new().to_string().replace('-', "");
    Ok((
        ProtocolConfig::Mqtt(MqttConnectionConfig {
            url,
            client_id: format!("rm{}", &identity[11..]),
            username: resolve(&input.username)?,
            password: resolve(
                input
                    .password
                    .value()
                    .ok_or("MQTT credential unavailable")?,
            )?,
            keep_alive_secs,
            clean_session: true,
            last_will: None,
            tls,
        }),
        ProtocolOperation::MqttPublish {
            topic,
            payload,
            qos: MqttQos::from_level(input.publish.qos.level()).ok_or("Invalid MQTT QoS")?,
            retain: input.publish.retain,
        },
    ))
}
