use std::collections::HashMap;
use std::time::Duration;

use async_trait::async_trait;
use rumqttc::{
    valid_filter, valid_topic, AsyncClient, Event, Incoming, LastWill, MqttOptions, Outgoing, QoS,
    Transport,
};
use tokio::sync::mpsc;

mod tracking;
use tracking::{Tracker, domain_qos};
use rustman_protocol_api::{MqttAction, MqttConfirmation, MqttMessageMetadata};
use tokio_util::sync::CancellationToken;
use tokio_util::task::AbortOnDropHandle;

use super::state_events::{emit_connection_state, try_emit_connection_state};
use rustman_protocol_api::endpoint::parse_network_endpoint;
use rustman_protocol_api::ProtocolAdapter;
use rustman_protocol_api::{
    ConnectionState, MqttConnectionConfig, MqttQos, ProtocolConfig, ProtocolError, ProtocolEvent,
    ProtocolKind, ProtocolOperation, SessionId,
};

struct MqttSession {
    client: AsyncClient,
    tracker: Tracker,
    cancellation: CancellationToken,
    event_task: AbortOnDropHandle<()>,
}

pub struct MqttAdapter {
    sessions: HashMap<SessionId, MqttSession>,
    reconnect: bool,
}

impl Default for MqttAdapter {
    fn default() -> Self {
        Self { sessions: HashMap::new(), reconnect: true }
    }
}

impl MqttAdapter {
    /// Finite workflows must not reconnect even when their event consumer stalls.
    pub fn without_reconnect() -> Self {
        Self { reconnect: false, ..Self::default() }
    }
}

#[async_trait]
impl ProtocolAdapter for MqttAdapter {
    fn kind(&self) -> ProtocolKind {
        ProtocolKind::Mqtt
    }

    fn validate_config(&self, config: &ProtocolConfig) -> Result<(), ProtocolError> {
        let ProtocolConfig::Mqtt(config) = config else {
            return Err(ProtocolError::InvalidConfiguration(
                "Adapter configuration mismatch".into(),
            ));
        };
        validate_mqtt_connection_config(config)
    }

    fn validate_operation(&self, operation: &ProtocolOperation) -> Result<(), ProtocolError> {
        match operation {
            ProtocolOperation::MqttPublish { topic, .. } => validate_topic_name(topic),
            ProtocolOperation::MqttSubscribe { topic, .. }
            | ProtocolOperation::MqttUnsubscribe { topic } => validate_topic_filter(topic),
            _ => Err(ProtocolError::InvalidConfiguration(
                "MQTT operation mismatch".into(),
            )),
        }
    }

    async fn connect(
        &mut self,
        session_id: SessionId,
        config: ProtocolConfig,
        events: mpsc::Sender<ProtocolEvent>,
    ) -> Result<(), ProtocolError> {
        if let Some(session) = self.sessions.get(&session_id) {
            if !session.event_task.is_finished() && !session.cancellation.is_cancelled() {
                return Err(ProtocolError::SessionAlreadyExists(session_id.as_str().to_string()));
            }
        }
        self.sessions.remove(&session_id);

        let ProtocolConfig::Mqtt(config) = config else {
            return Err(ProtocolError::InvalidConfiguration(
                "MQTT adapter received a non-MQTT configuration".to_string(),
            ));
        };
        let options = mqtt_options_from_config(&config)?;
        let (client, event_loop) = AsyncClient::new(options, 64);
        let cancellation = CancellationToken::new();

        emit_connection_state(
            &events,
            session_id.clone(),
            ProtocolKind::Mqtt,
            ConnectionState::Connecting,
        )
        .await;
        let tracker = Tracker::default();
        let event_task = tokio::spawn(run_event_loop(
            session_id.clone(),
            event_loop,
            tracker.clone(),
            cancellation.clone(),
            events,
            self.reconnect,
        ));

        self.sessions.insert(
            session_id,
            MqttSession {
                client,
                tracker,
                cancellation,
                event_task: AbortOnDropHandle::new(event_task),
            },
        );
        Ok(())
    }

    async fn disconnect(
        &mut self,
        session_id: &SessionId,
        events: mpsc::Sender<ProtocolEvent>,
    ) -> Result<(), ProtocolError> {
        let Some(session) = self.sessions.remove(session_id) else {
            return Err(ProtocolError::SessionNotFound(
                session_id.as_str().to_string(),
            ));
        };

        try_emit_connection_state(
            &events,
            session_id.clone(),
            ProtocolKind::Mqtt,
            ConnectionState::Disconnecting,
        );
        // A terminated transport cannot accept DISCONNECT. Stop still succeeds
        // once its task is joined or aborted; never retain a failed session.
        let disconnect_queued = !session.cancellation.is_cancelled()
            && !session.event_task.is_finished()
            && matches!(
                tokio::time::timeout(Duration::from_secs(1), session.client.disconnect()).await,
                Ok(Ok(()))
            );
        stop_mqtt_event_task(
            session.cancellation,
            session.event_task,
            disconnect_queued,
        )
        .await;
        emit_connection_state(
            &events,
            session_id.clone(),
            ProtocolKind::Mqtt,
            ConnectionState::Disconnected,
        )
        .await;
        Ok(())
    }

    async fn execute(
        &mut self,
        session_id: &SessionId,
        operation: ProtocolOperation,
        events: mpsc::Sender<ProtocolEvent>,
    ) -> Result<(), ProtocolError> {
        let Some(session) = self.sessions.get(session_id) else {
            return Err(ProtocolError::SessionNotFound(
                session_id.as_str().to_string(),
            ));
        };

        self.validate_operation(&operation)?;
        if session.cancellation.is_cancelled() || session.event_task.is_finished() {
            return Err(ProtocolError::Transport("MQTT session is no longer connected".into()));
        }
        let (action, topic, qos) = match &operation {
            ProtocolOperation::MqttPublish { topic, qos, .. } => (MqttAction::Publish, topic.clone(), mqtt_qos(*qos)),
            ProtocolOperation::MqttSubscribe { topic, qos } => (MqttAction::Subscribe, topic.clone(), mqtt_qos(*qos)),
            ProtocolOperation::MqttUnsubscribe { topic } => (MqttAction::Unsubscribe, topic.clone(), QoS::AtMostOnce),
            _ => return Err(ProtocolError::InvalidConfiguration("MQTT operation mismatch".into())),
        };
        let (result, mut guard) = session.tracker.begin(action, qos, session.cancellation.clone());
        let queued = match operation {
            ProtocolOperation::MqttPublish { topic, payload, retain, .. } => session.client.try_publish(topic, qos, retain, payload),
            ProtocolOperation::MqttSubscribe { topic, .. } => session.client.try_subscribe(topic, qos),
            ProtocolOperation::MqttUnsubscribe { topic } => session.client.try_unsubscribe(topic),
            _ => unreachable!("validated MQTT operation"),
        };
        if let Err(error) = queued {
            session.tracker.finish(MqttConfirmation::Interrupted);
            guard.completed = true;
            return Err(ProtocolError::Transport(error.to_string()));
        }
        let _ = events.send(ProtocolEvent::OperationQueued {
            session_id: session_id.clone(), kind: ProtocolKind::Mqtt,
            description: format!("{action:?} queued for {topic}; awaiting confirmation"),
        }).await;
        let confirmation = tokio::select! {
            biased;
            result = tokio::time::timeout(Duration::from_secs(10), result) => match result {
                Ok(Ok(value)) => value,
                Ok(Err(_)) => MqttConfirmation::Interrupted,
                Err(_) => MqttConfirmation::TimedOut,
            },
            _ = session.cancellation.cancelled() => MqttConfirmation::Interrupted,
        };
        guard.completed = matches!(confirmation, MqttConfirmation::Transmitted | MqttConfirmation::Acknowledged { .. } | MqttConfirmation::Rejected);
        guard.failure = confirmation.clone();
        let _ = events.send(ProtocolEvent::MqttConfirmed {
            session_id: session_id.clone(), action, topic, confirmation: confirmation.clone(),
        }).await;
        match confirmation {
            MqttConfirmation::Transmitted | MqttConfirmation::Acknowledged { .. } => Ok(()),
            MqttConfirmation::Rejected => Err(ProtocolError::Transport("MQTT subscription rejected by broker".into())),
            MqttConfirmation::TimedOut => Err(ProtocolError::Transport("MQTT confirmation timed out after 10 s; remote outcome is unknown; reconnect explicitly".into())),
            MqttConfirmation::Interrupted => Err(ProtocolError::Transport("MQTT operation interrupted; remote outcome is unknown".into())),
        }
    }

    async fn shutdown(&mut self, events: mpsc::Sender<ProtocolEvent>) -> Result<(), ProtocolError> {
        let session_ids: Vec<_> = self.sessions.keys().cloned().collect();
        for session_id in session_ids {
            self.disconnect(&session_id, events.clone()).await?;
        }
        Ok(())
    }
}

async fn stop_mqtt_event_task(
    cancellation: CancellationToken,
    mut event_task: AbortOnDropHandle<()>,
    wait_for_disconnect: bool,
) {
    const GRACEFUL_DISCONNECT_TIMEOUT: Duration = Duration::from_secs(1);
    const CANCELLATION_TIMEOUT: Duration = Duration::from_millis(250);

    if wait_for_disconnect
        && tokio::time::timeout(GRACEFUL_DISCONNECT_TIMEOUT, &mut event_task)
            .await
            .is_ok()
    {
        return;
    }

    cancellation.cancel();
    if tokio::time::timeout(CANCELLATION_TIMEOUT, &mut event_task)
        .await
        .is_err()
    {
        event_task.abort();
        let _ = event_task.await;
    }
}

fn mqtt_options_from_config(config: &MqttConnectionConfig) -> Result<MqttOptions, ProtocolError> {
    if config.client_id.trim().is_empty() {
        return Err(ProtocolError::InvalidConfiguration(
            "MQTT client id cannot be empty".to_string(),
        ));
    }
    if config.keep_alive_secs == 0 {
        return Err(ProtocolError::InvalidConfiguration(
            "MQTT keep alive must be greater than zero".to_string(),
        ));
    }

    let mut url = parse_network_endpoint(
        "MQTT",
        &config.url,
        &["mqtt", "mqtts", "tcp", "ssl", "ws", "wss"],
    )?;
    let url_credentials = (!url.username().is_empty()).then(|| {
        (
            url.username().to_string(),
            url.password().unwrap_or_default().to_string(),
        )
    });
    let websocket = matches!(url.scheme(), "ws" | "wss");
    if matches!(url.scheme(), "mqtts" | "ssl" | "wss") {
        crate::install_tls_provider();
    }
    let mut options = if websocket {
        let secure = url.scheme() == "wss";
        url.set_username("").map_err(|_| {
            ProtocolError::InvalidConfiguration("Invalid MQTT URL username".to_string())
        })?;
        url.set_password(None).map_err(|_| {
            ProtocolError::InvalidConfiguration("Invalid MQTT URL password".to_string())
        })?;
        let port = url
            .port_or_known_default()
            .unwrap_or(if secure { 443 } else { 80 });
        let mut options = MqttOptions::new(config.client_id.trim(), url.to_string(), port);
        options.set_transport(if secure {
            Transport::wss_with_default_config()
        } else {
            Transport::ws()
        });
        options
    } else {
        url.query_pairs_mut()
            .append_pair("client_id", config.client_id.trim());
        MqttOptions::parse_url(url.as_str()).map_err(|error| {
            ProtocolError::InvalidConfiguration(format!("Invalid MQTT URL options: {error}"))
        })?
    };
    if let Some(tls) = &config.tls {
        if !rustman_protocol_api::matches_tls_scope(&tls.origin, &config.url) {
            return Err(ProtocolError::InvalidConfiguration("MQTT endpoint does not match the selected secure TLS scope".into()));
        }
        let tls = crate::http_tls::rustls_client(tls)?.into();
        options.set_transport(if websocket { Transport::wss_with_config(tls) } else { Transport::tls_with_config(tls) });
    }
    options.set_keep_alive(Duration::from_secs(config.keep_alive_secs));
    options.set_clean_session(config.clean_session);
    if !config.username.is_empty() || !config.password.is_empty() {
        options.set_credentials(config.username.clone(), config.password.clone());
    } else if websocket {
        if let Some((username, password)) = url_credentials {
            options.set_credentials(username, password);
        }
    }
    if let Some(last_will) = &config.last_will {
        validate_topic_name(&last_will.topic)?;
        options.set_last_will(LastWill::new(
            last_will.topic.trim(),
            last_will.payload.clone(),
            mqtt_qos(last_will.qos),
            last_will.retain,
        ));
    }
    Ok(options)
}

pub(crate) fn validate_mqtt_connection_config(
    config: &MqttConnectionConfig,
) -> Result<(), ProtocolError> {
    mqtt_options_from_config(config).map(|_| ())
}

fn validate_topic_name(topic: &str) -> Result<(), ProtocolError> {
    let topic = topic.trim();
    if topic.is_empty() {
        return Err(invalid_mqtt_topic("MQTT topic name cannot be empty"));
    }
    if topic.contains('\0') {
        return Err(invalid_mqtt_topic(
            "MQTT topic name cannot contain null characters",
        ));
    }
    if !mqtt_topic_name_is_valid(topic) {
        return Err(invalid_mqtt_topic(
            "MQTT topic names cannot contain wildcard characters",
        ));
    }
    Ok(())
}

fn validate_topic_filter(filter: &str) -> Result<(), ProtocolError> {
    let filter = filter.trim();
    if filter.contains('\0') {
        return Err(invalid_mqtt_topic(
            "MQTT topic filters cannot contain null characters",
        ));
    }
    if !mqtt_topic_filter_is_valid(filter) {
        return Err(invalid_mqtt_topic("Invalid MQTT topic filter"));
    }
    Ok(())
}

pub(crate) fn mqtt_topic_name_is_valid(topic: &str) -> bool {
    let topic = topic.trim();
    !topic.is_empty() && !topic.contains('\0') && valid_topic(topic)
}

pub(crate) fn mqtt_topic_filter_is_valid(filter: &str) -> bool {
    let filter = filter.trim();
    !filter.contains('\0') && valid_filter(filter)
}

fn invalid_mqtt_topic(message: &str) -> ProtocolError {
    ProtocolError::InvalidConfiguration(message.to_string())
}

const fn mqtt_qos(qos: MqttQos) -> QoS {
    match qos {
        MqttQos::AtMostOnce => QoS::AtMostOnce,
        MqttQos::AtLeastOnce => QoS::AtLeastOnce,
        MqttQos::ExactlyOnce => QoS::ExactlyOnce,
    }
}

async fn run_event_loop(
    session_id: SessionId,
    event_loop: rumqttc::EventLoop,
    tracker: Tracker,
    cancellation: CancellationToken,
    events: mpsc::Sender<ProtocolEvent>,
    reconnect: bool,
) {
    // Cancellation must drop the transport even if payload delivery is blocked.
    tokio::select! {
        biased;
        _ = cancellation.cancelled() => {},
        _ = poll_mqtt_events(session_id.clone(), event_loop, tracker.clone(), cancellation.clone(), events.clone(), reconnect) => {},
    }
    tracker.finish(MqttConfirmation::Interrupted);
    if let Some(failure) = tracker.terminal_failure() {
        // A session stop can preempt the operation relay. Preserve the reason on
        // the connection stream as well, before its terminal state.
        let message = if failure == MqttConfirmation::TimedOut {
            "MQTT confirmation timed out after 10 s; remote outcome unknown; reconnect explicitly"
        } else {
            "MQTT operation interrupted; remote outcome unknown; reconnect explicitly"
        };
        let _ = events.send(ProtocolEvent::Error {
            session_id: Some(session_id.clone()), kind: Some(ProtocolKind::Mqtt), message: message.into(),
            affects_connection: true, will_retry: false,
        }).await;
    }
    emit_connection_state(&events, session_id, ProtocolKind::Mqtt, ConnectionState::Disconnected).await;
}

async fn poll_mqtt_events(
    session_id: SessionId,
    mut event_loop: rumqttc::EventLoop,
    tracker: Tracker,
    cancellation: CancellationToken,
    events: mpsc::Sender<ProtocolEvent>,
    reconnect: bool,
) {
    let mut acknowledged = false;
    loop {
        tokio::select! {
            _ = cancellation.cancelled() => break,
            event = event_loop.poll() => {
                if let Ok(event) = &event { tracker.observe(event); }
                match event {
                    Ok(Event::Incoming(Incoming::ConnAck(_))) => {
                        acknowledged = true;
                        emit_connection_state(
                            &events,
                            session_id.clone(),
                            ProtocolKind::Mqtt,
                            ConnectionState::Connected,
                        )
                        .await;
                    }
                    Ok(Event::Incoming(Incoming::Publish(message))) => {
                        let _ = events
                            .send(ProtocolEvent::MqttMessageReceived {
                                session_id: session_id.clone(),
                                topic: message.topic,
                                payload: message.payload.to_vec(),
                                metadata: MqttMessageMetadata { qos: domain_qos(message.qos), retain: message.retain, dup: message.dup },
                            })
                            .await;
                    }
                    Ok(Event::Outgoing(Outgoing::Disconnect)) => {
                        break;
                    }
                    Ok(_) => {}
                    Err(error) => {
                        tracker.finish(MqttConfirmation::Interrupted);
                        // Public cleanup drains queued/inflight requests. Never let a fresh
                        // transport silently replay application publishes after uncertainty.
                        event_loop.clean();
                        event_loop.pending.clear();
                        let (message, retry) = mqtt_failure(&error, acknowledged);
                        acknowledged = false;
                        if !retry || !reconnect {
                            cancellation.cancel();
                            // Drop the transport before potentially backpressured UI delivery.
                            drop(event_loop);
                            let _ = events.send(ProtocolEvent::Error { session_id: Some(session_id.clone()), kind: Some(ProtocolKind::Mqtt), message: message.into(), affects_connection: true, will_retry: false }).await;
                            emit_connection_state(&events, session_id, ProtocolKind::Mqtt, ConnectionState::Disconnected).await;
                            return;
                        }
                        let _ = events.send(ProtocolEvent::Error {
                            session_id: Some(session_id.clone()), kind: Some(ProtocolKind::Mqtt),
                            message: message.into(), affects_connection: true, will_retry: true,
                        }).await;
                        emit_connection_state(
                            &events,
                            session_id.clone(),
                            ProtocolKind::Mqtt,
                            ConnectionState::Reconnecting,
                        )
                        .await;
                        tokio::select! {
                            _ = cancellation.cancelled() => break,
                            _ = tokio::time::sleep(Duration::from_secs(1)) => {}
                        }
                    }
                }
            }
        }
    }
}

fn mqtt_failure(error: &rumqttc::ConnectionError, acknowledged: bool) -> (&'static str, bool) {
    use rumqttc::{ConnectionError as E, ConnectReturnCode};
    match error {
        E::ConnectionRefused(ConnectReturnCode::ServiceUnavailable) => ("MQTT broker unavailable; reconnecting", true),
        E::ConnectionRefused(_) => ("MQTT authentication or client configuration rejected; check credentials and reconnect", false),
        E::Tls(_) => ("MQTT TLS connection failed; verify certificate scope, trust and client identity", false),
        E::MqttState(_) if !acknowledged => ("MQTT CONNECT negotiation failed; verify credentials, TLS and broker settings", false),
        E::Io(e) | E::MqttState(rumqttc::StateError::Io(e))
        | E::MqttState(rumqttc::StateError::Deserialization(rumqttc::mqttbytes::Error::Io(e)))
            if matches!(e.kind(), std::io::ErrorKind::InvalidData | std::io::ErrorKind::InvalidInput | std::io::ErrorKind::PermissionDenied) => ("MQTT transport validation failed; check TLS and configuration", false),
        E::Io(_) | E::NetworkTimeout | E::FlushTimeout
        | E::MqttState(rumqttc::StateError::Deserialization(rumqttc::mqttbytes::Error::Io(_)))
        | E::MqttState(rumqttc::StateError::Io(_) | rumqttc::StateError::ConnectionAborted | rumqttc::StateError::AwaitPingResp | rumqttc::StateError::CollisionTimeout) => ("MQTT connection interrupted; reconnecting", true),
        _ => ("MQTT protocol or handshake failed; check configuration and reconnect", false),
    }
}
