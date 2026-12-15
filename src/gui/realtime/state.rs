use rumqttc::{matches as mqtt_topic_matches, valid_filter};
use serde::{Deserialize, Serialize};

use crate::gui::protocol::MqttQos;

pub const MQTT_ALL_TOPICS_TAB: &str = "All Topics";

pub fn mqtt_log_tab_is_all(tab: &str) -> bool {
    matches!(tab, "All" | MQTT_ALL_TOPICS_TAB)
}

pub fn mqtt_log_tab_matches_destination(tab: &str, destination: Option<&str>) -> bool {
    if mqtt_log_tab_is_all(tab) {
        return true;
    }
    destination.is_some_and(|destination| {
        valid_filter(tab) && mqtt_topic_matches(destination, tab)
    })
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MqttSubscriptionDraft {
    pub topic: String,
    pub qos: MqttQos,
}

impl<'de> Deserialize<'de> for MqttSubscriptionDraft {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum SubscriptionRepresentation {
            Topic(String),
            Structured {
                topic: String,
                #[serde(default)]
                qos: MqttQos,
            },
        }

        Ok(match SubscriptionRepresentation::deserialize(deserializer)? {
            SubscriptionRepresentation::Topic(topic) => Self {
                topic,
                qos: MqttQos::AtMostOnce,
            },
            SubscriptionRepresentation::Structured { topic, qos } => Self { topic, qos },
        })
    }
}

impl Default for MqttSubscriptionDraft {
    fn default() -> Self {
        Self {
            topic: String::new(),
            qos: MqttQos::ExactlyOnce,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RealtimeDrafts {
    pub sse_request_id: Option<String>,
    pub sse_url: String,
    pub sse_event: String,
    pub socketio_request_id: Option<String>,
    pub socketio_url: String,
    pub socketio_path: String,
    pub socketio_event: String,
    pub socketio_message: String,
    pub socketio_request_ack: bool,
    pub socketio_encoding: rustman_application::payloads::PayloadEncoding,
    pub socketio_attachments: Vec<rustman_application::domain::request::BinaryAttachment>,
    pub socketio_auth_type: String,
    pub socketio_auth_enabled: bool,
    pub socketio_auth_token: String,
    pub mqtt_request_id: Option<String>,
    pub mqtt_url: String,
    pub mqtt_event: String,
    pub mqtt_message: String,
    pub mqtt_encoding: rustman_application::payloads::PayloadEncoding,
    pub mqtt_client_id: String,
    pub mqtt_username: String,
    pub mqtt_password: String,
    pub mqtt_keep_alive: String,
    pub mqtt_clean_session: bool,
    pub mqtt_last_will_topic: String,
    pub mqtt_last_will_message: String,
    pub mqtt_last_will_qos: MqttQos,
    pub mqtt_last_will_retain: bool,
    pub mqtt_publish_qos: MqttQos,
    pub mqtt_publish_retain: bool,
    pub mqtt_subscriptions: Vec<MqttSubscriptionDraft>,
    pub mqtt_log_tabs: Vec<String>,
    pub mqtt_active_sub: usize,
    pub mqtt_active_log: usize,
}

impl Default for RealtimeDrafts {
    fn default() -> Self {
        Self {
            sse_request_id: None,
            sse_url: String::new(),
            sse_event: String::new(),
            socketio_request_id: None,
            socketio_url: String::new(),
            socketio_path: String::new(),
            socketio_event: String::new(),
            socketio_message: String::new(),
            socketio_request_ack: false,
            socketio_encoding: Default::default(),
            socketio_attachments: Vec::new(),
            socketio_auth_type: "None".to_string(),
            socketio_auth_enabled: true,
            socketio_auth_token: String::new(),
            mqtt_request_id: None,
            mqtt_url: String::new(),
            mqtt_event: String::new(),
            mqtt_message: String::new(),
            mqtt_encoding: Default::default(),
            mqtt_client_id: "rustman".to_string(),
            mqtt_username: String::new(),
            mqtt_password: String::new(),
            mqtt_keep_alive: "60".to_string(),
            mqtt_clean_session: true,
            mqtt_last_will_topic: String::new(),
            mqtt_last_will_message: String::new(),
            mqtt_last_will_qos: MqttQos::AtMostOnce,
            mqtt_last_will_retain: false,
            mqtt_publish_qos: MqttQos::AtMostOnce,
            mqtt_publish_retain: false,
            mqtt_subscriptions: Vec::new(),
            mqtt_log_tabs: vec![MQTT_ALL_TOPICS_TAB.to_string()],
            mqtt_active_sub: 0,
            mqtt_active_log: 0,
        }
    }
}

impl RealtimeDrafts {
    pub fn normalize_mqtt_log_tabs(&mut self) {
        let selected = self.mqtt_log_tabs.get(self.mqtt_active_log).cloned();
        let mut normalized = vec![MQTT_ALL_TOPICS_TAB.to_string()];
        for tab in &self.mqtt_log_tabs {
            let tab = tab.trim();
            if tab.is_empty()
                || mqtt_log_tab_is_all(tab)
                || normalized.iter().any(|existing| existing == tab)
            {
                continue;
            }
            normalized.push(tab.to_string());
        }
        self.mqtt_active_log = selected
            .as_deref()
            .filter(|tab| !mqtt_log_tab_is_all(tab))
            .and_then(|selected| normalized.iter().position(|tab| tab == selected))
            .unwrap_or(0);
        self.mqtt_log_tabs = normalized;
    }
}

#[derive(Debug, Clone, Default)]
pub struct RealtimeStore {
    pub drafts: RealtimeDrafts,
}
