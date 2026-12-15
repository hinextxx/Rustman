//! Saved NATS authoring input, never a live session, subscription or ACK handle.
use serde::{Deserialize, Serialize};

use super::{InputRow, PayloadEncoding};

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NatsDefinition {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub security: Option<super::NatsSecuritySelection>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub jetstream: Option<NatsJetStreamDefinition>,
    pub endpoint: String,
    pub timeout_ms: u32,
    pub subject: String,
    pub reply: String,
    pub headers: Vec<InputRow>,
    pub payload: String,
    pub payload_encoding: PayloadEncoding,
    pub subscriptions: Vec<NatsSubscriptionDefinition>,
}

impl std::fmt::Debug for NatsDefinition {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NatsDefinition").finish_non_exhaustive()
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NatsSubscriptionDefinition {
    pub subject: String,
    pub queue_group: String,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NatsJetStreamDefinition {
    pub stream: String,
    pub consumer: String,
    pub message_id: String,
    pub max_messages: u8,
}

impl Default for NatsJetStreamDefinition {
    fn default() -> Self {
        Self {
            stream: String::new(),
            consumer: String::new(),
            message_id: String::new(),
            max_messages: 1,
        }
    }
}

impl Default for NatsDefinition {
    fn default() -> Self {
        Self {
            security: None,
            jetstream: None,
            endpoint: String::new(),
            timeout_ms: 2_000,
            subject: String::new(),
            reply: String::new(),
            headers: Vec::new(),
            payload: String::new(),
            payload_encoding: PayloadEncoding::Text,
            subscriptions: Vec::new(),
        }
    }
}

impl NatsDefinition {
    /// Preserve incomplete editing input, but bound storage independently of execution.
    pub fn validate_for_save(&self) -> Result<(), &'static str> {
        if let Some(security) = &self.security {
            security.validate_for_save()?;
        }
        if let Some(jetstream) = &self.jetstream {
            if jetstream.stream.len() > 256
                || jetstream.consumer.len() > 256
                || jetstream.message_id.len() > 256
                || !(1..=4).contains(&jetstream.max_messages)
            {
                return Err(
                    "JetStream drafts require 256-byte fields and a fetch count from 1 to 4",
                );
            }
        }
        if self.endpoint.len() > 2048 || self.subject.len() > 256 || self.reply.len() > 256 {
            return Err("NATS endpoint or subject exceeds its saved input limit");
        }
        if self.payload.len() > 256 * 1024 {
            return Err("NATS payload draft exceeds 256 KiB");
        }
        if self.headers.len() > 32
            || self.headers.iter().fold(0usize, |sum, row| {
                sum.saturating_add(row.key.len())
                    .saturating_add(row.value.len())
                    .saturating_add(4)
            }) > 8 * 1024
        {
            return Err("NATS header drafts require at most 32 rows totaling 8 KiB");
        }
        if self.subscriptions.len() > 8
            || self
                .subscriptions
                .iter()
                .any(|row| row.subject.len() > 256 || row.queue_group.len() > 256)
        {
            return Err(
                "NATS requires at most 8 saved subscriptions with 256-byte subjects and queue groups",
            );
        }
        Ok(())
    }
}
