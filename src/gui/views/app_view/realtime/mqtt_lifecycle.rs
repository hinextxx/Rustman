use super::*;
use rustman_application::protocol::{ExecutionId, MqttAction, MqttConfirmation};

impl RustmanAppView {
    pub(in crate::gui::views::app_view) fn queue_mqtt_operation(
        &mut self,
        key: String,
        operation: ProtocolOperation,
    ) -> Result<(), String> {
        let (action, topic) = match &operation {
            ProtocolOperation::MqttPublish { topic, .. } => (MqttAction::Publish, topic.clone()),
            ProtocolOperation::MqttSubscribe { topic, .. } => {
                (MqttAction::Subscribe, topic.clone())
            }
            ProtocolOperation::MqttUnsubscribe { topic } => {
                (MqttAction::Unsubscribe, topic.clone())
            }
            _ => return Err("Invalid MQTT operation".into()),
        };
        self.realtime
            .mqtt
            .workflow
            .validate_admission(action, &key, &topic)?;
        let execution_id = ExecutionId::new();
        self.protocol
            .sessions
            .send(ProtocolCommand::Execute {
                execution_id,
                session_id: self.protocol.mqtt_session_id.clone(),
                operation,
            })
            .map_err(|error| error.user_message())?;
        self.realtime
            .mqtt
            .workflow
            .queued(execution_id, action, key, topic);
        Ok(())
    }

    pub(in crate::gui::views::app_view) fn apply_mqtt_lifecycle_event(
        &mut self,
        event: &ProtocolEvent,
        cx: &mut Context<Self>,
    ) {
        let feedback = match event {
            ProtocolEvent::ExecutionEvent {
                execution_id,
                event,
            } => match event.as_ref() {
                ProtocolEvent::MqttConfirmed {
                    session_id,
                    action,
                    topic,
                    confirmation,
                } if session_id == &self.protocol.mqtt_session_id => self
                    .realtime
                    .mqtt
                    .workflow
                    .confirmed(*execution_id, *action, topic, confirmation)
                    .map(|message| {
                        (
                            message,
                            !matches!(
                                confirmation,
                                MqttConfirmation::Transmitted
                                    | MqttConfirmation::Acknowledged { .. }
                            ),
                            Some(topic.clone()),
                        )
                    }),
                _ => None,
            },
            ProtocolEvent::ExecutionFinished {
                session_id,
                execution_id,
                outcome,
                ..
            } if session_id == &self.protocol.mqtt_session_id => self
                .realtime
                .mqtt
                .workflow
                .finished(*execution_id, outcome)
                .map(|message| (message, true, None)),
            _ => None,
        };
        if let Some((message, error, topic)) = feedback {
            self.append_mqtt_log(
                if error { "Error" } else { "System" },
                message.clone(),
                topic,
            );
            if error {
                self.set_local_error_message(message, cx);
            } else {
                self.set_local_toast_message(message, cx);
            }
        }
    }

    pub(in crate::gui::views::app_view) fn unsubscribe_mqtt_subscription(
        &mut self,
        index: usize,
        cx: &mut Context<Self>,
    ) {
        let Some(definition) = self.realtime.store.drafts.mqtt_subscriptions.get(index) else {
            return;
        };
        let key = definition.topic.trim().to_string();
        let Some(live) = self.realtime.mqtt.workflow.subscription(&key) else {
            return;
        };
        if self.realtime.mqtt.connection_state != ConnectionState::Connected
            || !live.status.can_unsubscribe()
        {
            return;
        }
        let topic = live.resolved_topic.clone();
        match self.queue_mqtt_operation(key, ProtocolOperation::MqttUnsubscribe { topic }) {
            Ok(()) => self
                .set_local_toast_message("Unsubscribe queued; saved definition is unchanged", cx),
            Err(error) => self.set_local_error_message(error, cx),
        }
    }
}
