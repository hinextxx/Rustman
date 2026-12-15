use crate::MqttQos;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MqttAction {
    Publish,
    Subscribe,
    Unsubscribe,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MqttConfirmation {
    Transmitted,
    Acknowledged { granted_qos: Option<MqttQos> },
    Rejected,
    TimedOut,
    Interrupted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct MqttMessageMetadata {
    pub qos: MqttQos,
    pub retain: bool,
    pub dup: bool,
}
