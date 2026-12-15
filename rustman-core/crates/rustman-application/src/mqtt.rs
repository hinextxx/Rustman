//! Ephemeral MQTT operation and subscription projections, independent of widgets.
use rustman_protocol_api::{ExecutionId, ExecutionOutcome, MqttAction, MqttConfirmation, MqttQos};
use std::collections::HashMap;
pub mod topics;

#[derive(Debug, Clone, Default)]
pub enum SubscriptionStatus {
    #[default]
    Inactive,
    Pending,
    Subscribed(MqttQos),
    Unsubscribed,
    Failed,
    Unknown,
}

impl SubscriptionStatus {
    pub fn label(&self) -> String {
        match self {
            Self::Inactive => "Not confirmed".into(),
            Self::Pending => "Pending confirmation".into(),
            Self::Subscribed(qos) => format!("Subscribed - QoS {}", qos_number(*qos)),
            Self::Unsubscribed => "Unsubscribed".into(),
            Self::Failed => "Rejected / failed".into(),
            Self::Unknown => "Unknown - unsubscribe or reconnect".into(),
        }
    }
    pub fn locked(&self) -> bool {
        matches!(self, Self::Pending | Self::Subscribed(_) | Self::Unknown)
    }
    pub fn can_unsubscribe(&self) -> bool {
        matches!(self, Self::Subscribed(_) | Self::Unknown)
    }
}

#[derive(Default)]
pub struct Subscription {
    pub resolved_topic: String,
    pub status: SubscriptionStatus,
}

struct Pending {
    action: MqttAction,
    key: String,
    topic: String,
}

#[derive(Default)]
pub struct MqttWorkflow {
    operations: HashMap<ExecutionId, Pending>,
    subscriptions: HashMap<String, Subscription>,
}

impl MqttWorkflow {
    pub fn subscription(&self, key: &str) -> Option<&Subscription> {
        self.subscriptions.get(key)
    }
    pub fn reset(&mut self) {
        self.operations.clear();
        self.subscriptions.clear();
    }
    pub fn forget(&mut self, key: &str) {
        self.subscriptions.remove(key);
    }
    pub fn validate_admission(
        &self,
        action: MqttAction,
        key: &str,
        topic: &str,
    ) -> Result<(), String> {
        if self.operations.len() >= 64
            || (action != MqttAction::Publish
                && !self.subscriptions.contains_key(key)
                && self.subscriptions.len() >= 256)
        {
            return Err("MQTT operation capacity reached; wait or reconnect".into());
        }
        if action != MqttAction::Publish
            && self
                .operations
                .values()
                .any(|pending| pending.action != MqttAction::Publish && pending.key == key)
        {
            return Err("This subscription is awaiting broker confirmation".into());
        }
        if action == MqttAction::Subscribe
            && self.subscriptions.values().any(|subscription| {
                subscription.resolved_topic == topic && subscription.status.locked()
            })
        {
            return Err("This resolved topic already has an active or pending subscription; unsubscribe first".into());
        }
        if action == MqttAction::Unsubscribe
            && !self.subscriptions.get(key).is_some_and(|subscription| {
                subscription.resolved_topic == topic && subscription.status.can_unsubscribe()
            })
        {
            return Err("No confirmed or uncertain live subscription to cancel".into());
        }
        Ok(())
    }
    pub fn queued(&mut self, id: ExecutionId, action: MqttAction, key: String, topic: String) {
        if action != MqttAction::Publish {
            self.subscriptions.insert(
                key.clone(),
                Subscription {
                    resolved_topic: topic.clone(),
                    status: SubscriptionStatus::Pending,
                },
            );
        }
        self.operations.insert(id, Pending { action, key, topic });
    }
    pub fn confirmed(
        &mut self,
        id: ExecutionId,
        action: MqttAction,
        topic: &str,
        confirmation: &MqttConfirmation,
    ) -> Option<String> {
        let pending = self.operations.get(&id)?;
        if pending.action != action || pending.topic != topic {
            return None;
        }
        let pending = self.operations.remove(&id)?;
        if let Some(subscription) = self
            .subscriptions
            .get_mut(&pending.key)
            .filter(|_| action != MqttAction::Publish)
        {
            subscription.status = match (action, confirmation) {
                (
                    MqttAction::Subscribe,
                    MqttConfirmation::Acknowledged {
                        granted_qos: Some(qos),
                    },
                ) => SubscriptionStatus::Subscribed(*qos),
                (MqttAction::Unsubscribe, MqttConfirmation::Acknowledged { .. }) => {
                    SubscriptionStatus::Unsubscribed
                }
                (_, MqttConfirmation::Rejected) => SubscriptionStatus::Failed,
                _ => SubscriptionStatus::Unknown,
            };
        }
        Some(confirmation_message(action, topic, confirmation))
    }
    pub fn finished(&mut self, id: ExecutionId, outcome: &ExecutionOutcome) -> Option<String> {
        let pending = self.operations.remove(&id)?;
        if let Some(subscription) = self
            .subscriptions
            .get_mut(&pending.key)
            .filter(|_| pending.action != MqttAction::Publish)
        {
            subscription.status = SubscriptionStatus::Unknown;
        }
        Some(match outcome {
            ExecutionOutcome::Failed(message) => {
                format!("{:?} {}: {message}", pending.action, pending.topic)
            }
            _ => format!(
                "{:?} {} interrupted without confirmation; remote outcome is unknown",
                pending.action, pending.topic
            ),
        })
    }
}

pub const fn qos_number(qos: MqttQos) -> u8 {
    match qos {
        MqttQos::AtMostOnce => 0,
        MqttQos::AtLeastOnce => 1,
        MqttQos::ExactlyOnce => 2,
    }
}

pub fn confirmation_message(
    action: MqttAction,
    topic: &str,
    confirmation: &MqttConfirmation,
) -> String {
    let detail = match confirmation {
        MqttConfirmation::Transmitted => "transmitted (QoS 0; no broker acknowledgement)".into(),
        MqttConfirmation::Acknowledged {
            granted_qos: Some(qos),
        } => format!("broker confirmed; granted QoS {}", qos_number(*qos)),
        MqttConfirmation::Acknowledged { .. } if action == MqttAction::Publish => {
            "broker confirmed (not subscriber delivery)".into()
        }
        MqttConfirmation::Acknowledged { .. } => "broker confirmed".into(),
        MqttConfirmation::Rejected => "rejected by broker".into(),
        MqttConfirmation::TimedOut => {
            "timed out after 10 s; remote outcome unknown; reconnect explicitly".into()
        }
        MqttConfirmation::Interrupted => "interrupted; remote outcome unknown".into(),
    };
    format!("{action:?} {topic}: {detail}")
}
