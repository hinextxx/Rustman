//! The WS echo and MQTT publisher share the application protocol event queue.
use super::{Fixture, Samples, DEADLINE};
use anyhow::{bail, ensure, Context, Result};
use rustman_application::{
    mqtt::topics::ObservedTopics,
    protocol::*,
    sessions::{network_sessions, NetworkSessionEvents, NetworkSessions},
    simulator::{SimulatorInstance, SimulatorKind, SimulatorProfile},
    simulators::LocalSimulators,
};
use rustman_network::{MqttAdapter, WebSocketAdapter};
use rustman_protocol_runtime::{spawn_protocol_runtime, AdapterRegistration};
use serde_json::{json, Value};
use std::fs;
use tokio::time::{timeout, Instant};

pub(super) struct Network {
    client: NetworkSessions,
    events: NetworkSessionEvents,
    ws: SessionId,
    mqtt: SessionId,
    topics: ObservedTopics,
}

impl Network {
    pub(super) fn new() -> Result<Self> {
        let (runtime, events) = spawn_protocol_runtime(vec![
            AdapterRegistration::of::<WebSocketAdapter>(),
            // Exercise explicit reconnect on a fresh broker port each time.
            AdapterRegistration::of_factory(MqttAdapter::without_reconnect),
        ]);
        let (client, events) = network_sessions(runtime, events);
        Ok(Self {
            client,
            events,
            ws: SessionId::new("ws")?,
            mqtt: SessionId::new("mqtt")?,
            topics: ObservedTopics::default(),
        })
    }

    async fn event(&mut self) -> Result<ProtocolEvent> {
        Ok(self
            .events
            .recv()
            .await
            .context("Network event stream closed")?
            .into_payload())
    }

    async fn state(&mut self, id: &SessionId, expected: ConnectionState) -> Result<()> {
        loop {
            match self.event().await? {
                ProtocolEvent::ConnectionStateChanged {
                    session_id, state, ..
                } if &session_id == id && state == expected => return Ok(()),
                ProtocolEvent::Error {
                    session_id: Some(session_id),
                    will_retry: false,
                    ..
                } if session_id == *id && expected == ConnectionState::Disconnected => {}
                ProtocolEvent::Error { message, .. } => bail!(message),
                ProtocolEvent::MessageReceived {
                    session_id,
                    destination,
                    ..
                } if session_id == self.ws
                    && session_id == *id
                    && destination == "close"
                    && expected == ConnectionState::Disconnected => {}
                ProtocolEvent::MqttMessageReceived { .. }
                | ProtocolEvent::MessageReceived { .. } => {
                    bail!("Message outside an admitted exchange")
                }
                _ => {}
            }
        }
    }

    fn run(&self, id: &SessionId, operation: ProtocolOperation) -> Result<ExecutionId> {
        let execution_id = ExecutionId::new();
        self.client.send(ProtocolCommand::Execute {
            session_id: id.clone(),
            execution_id,
            operation,
        })?;
        Ok(execution_id)
    }

    async fn connect(&mut self, ws: String, mqtt: String) -> Result<()> {
        let clients = [
            (
                self.ws.clone(),
                ProtocolConfig::WebSocket(WebSocketConnectionConfig {
                    url: ws,
                    headers: vec![],
                    subprotocols: vec![],
                    timeout_ms: 3000,
                    security: Default::default(),
                    max_message_bytes: 65536,
                    accept_invalid_certificates: false,
                    accept_invalid_hostnames: false,
                }),
            ),
            (
                self.mqtt.clone(),
                ProtocolConfig::Mqtt(MqttConnectionConfig {
                    url: mqtt,
                    client_id: "sustained".into(),
                    username: String::new(),
                    password: String::new(),
                    keep_alive_secs: 10,
                    clean_session: true,
                    last_will: None,
                    tls: None,
                }),
            ),
        ];
        for (session_id, config) in clients {
            self.client.send(ProtocolCommand::Connect {
                session_id: session_id.clone(),
                config,
            })?;
            self.state(&session_id, ConnectionState::Connected).await?;
        }
        let pending = self.run(
            &self.mqtt,
            ProtocolOperation::MqttSubscribe {
                topic: "sustained/#".into(),
                qos: MqttQos::AtMostOnce,
            },
        )?;
        loop {
            match self.event().await? {
                ProtocolEvent::ExecutionFinished {
                    execution_id,
                    outcome,
                    session_id,
                    ..
                } => {
                    ensure!(
                        session_id == self.mqtt
                            && execution_id == pending
                            && outcome == ExecutionOutcome::Completed
                    );
                    break;
                }
                ProtocolEvent::Error { message, .. } => bail!(message),
                ProtocolEvent::MqttMessageReceived { .. }
                | ProtocolEvent::MessageReceived { .. } => bail!("Unexpected replay on connect"),
                _ => {}
            }
        }
        Ok(())
    }

    async fn exchange(
        &mut self,
        epoch: usize,
        seq: usize,
        ws_latency: &mut Samples,
        mqtt_latency: &mut Samples,
    ) -> Result<()> {
        let expected = format!("ws/{epoch}/{seq}");
        let topic = format!("sustained/{epoch}/{seq}");
        let start = Instant::now();
        let ws = self.run(
            &self.ws,
            ProtocolOperation::WebSocketSend {
                message: WebSocketMessage::Text(expected.clone()),
            },
        )?;
        let mqtt = self.run(
            &self.mqtt,
            ProtocolOperation::MqttPublish {
                topic: topic.clone(),
                payload: topic.as_bytes().to_owned(),
                qos: MqttQos::AtMostOnce,
                retain: false,
            },
        )?;
        // Each send emits one completion and one incoming payload in either order.
        let mut pending = [true; 4];
        while pending.contains(&true) {
            let index = match self.event().await? {
                ProtocolEvent::ExecutionFinished {
                    execution_id,
                    session_id,
                    outcome,
                    ..
                } => {
                    ensure!(
                        outcome == ExecutionOutcome::Completed,
                        "Unexpected outcome {outcome:?}"
                    );
                    if session_id == self.ws && execution_id == ws {
                        0
                    } else if session_id == self.mqtt && execution_id == mqtt {
                        1
                    } else {
                        bail!("Wrong execution identity")
                    }
                }
                ProtocolEvent::MessageReceived {
                    session_id,
                    destination,
                    payload,
                    ..
                } => {
                    ensure!(
                        session_id == self.ws
                            && destination == "text"
                            && payload == expected.as_bytes(),
                        "Unexpected WebSocket frame {epoch}/{seq}"
                    );
                    ws_latency.record(start);
                    2
                }
                ProtocolEvent::MqttMessageReceived {
                    session_id,
                    topic: received,
                    payload,
                    metadata,
                } => {
                    ensure!(
                        session_id == self.mqtt && topic == received && payload == topic.as_bytes(),
                        "Unexpected MQTT message {epoch}/{seq}"
                    );
                    self.topics
                        .observe(&received, payload.len(), metadata, seq.to_string());
                    mqtt_latency.record(start);
                    3
                }
                ProtocolEvent::Error { message, .. } => bail!(message),
                _ => continue,
            };
            ensure!(std::mem::take(&mut pending[index]), "Duplicate delivery");
        }
        Ok(())
    }

    pub(super) async fn traffic(
        &mut self,
        fixture: &Fixture,
        epoch: usize,
        end: Instant,
    ) -> Result<Value> {
        let (mut ws, mut mqtt) = (Samples::default(), Samples::default());
        let mut timer = fixture.timer();
        let previous = self.topics.rows().len() as u64 + self.topics.omitted;
        let mut seq = 0;
        while timer.tick().await < end {
            timeout(DEADLINE, self.exchange(epoch, seq, &mut ws, &mut mqtt))
                .await
                .context("WS/MQTT round trip")??;
            seq += 1;
        }
        let total = previous + seq as u64;
        ensure!(self.topics.rows().len() as u64 == total.min(256));
        ensure!(self.topics.omitted == total.saturating_sub(256));
        Ok(json!({
            "ws": ws.report()?,
            "mqtt": mqtt.report()?,
            "topics_retained": self.topics.rows().len(),
            "topics_omitted": self.topics.omitted,
        }))
    }

    pub(super) async fn start(
        &mut self,
        fixture: &Fixture,
        services: &LocalSimulators,
        epoch: usize,
    ) -> Result<[SimulatorInstance; 2]> {
        let ws = services
            .start(SimulatorProfile::loopback(SimulatorKind::WebSocket))
            .await?;
        let mqtt = services
            .start(SimulatorProfile::loopback(SimulatorKind::Mqtt))
            .await?;
        fs::write(
            fixture.root.join(format!("ports-{epoch}")),
            format!("{} {}", ws.bound_address.port(), mqtt.bound_address.port()),
        )?;
        let ws_url = ws
            .endpoints
            .iter()
            .find(|e| e.name == "Echo")
            .context("WS endpoint")?
            .uri
            .clone();
        let mqtt_url = mqtt
            .endpoints
            .iter()
            .find(|e| e.name == "MQTT broker")
            .context("MQTT endpoint")?
            .uri
            .clone();
        timeout(DEADLINE, self.connect(ws_url, mqtt_url))
            .await
            .context("WS/MQTT connect")??;
        Ok([ws, mqtt])
    }

    pub(super) async fn stop(
        &mut self,
        services: &LocalSimulators,
        instances: [SimulatorInstance; 2],
    ) -> Result<()> {
        let sessions = [self.ws.clone(), self.mqtt.clone()];
        for (instance, id) in instances.into_iter().zip(sessions) {
            services.stop(instance.id).await?;
            timeout(DEADLINE, self.state(&id, ConnectionState::Disconnected))
                .await
                .context("WS/MQTT peer loss")??;
            drop(tokio::net::TcpListener::bind(instance.bound_address).await?);
        }
        ensure!(services.list().await?.is_empty());
        Ok(())
    }

    pub(super) async fn shutdown(&self) -> Result<()> {
        self.client.shutdown().await?;
        Ok(())
    }
}
