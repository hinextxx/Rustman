//! Core NATS use cases. Hosts supply a connector; persistence contains definitions only.
mod jetstream;
mod owner;
pub use jetstream::{prepare_jetstream_fetch, prepare_jetstream_publish};
pub use owner::{NatsClient, NatsInbox, NatsService};
mod security;
pub use security::{NatsCredentials, PreparedNatsConnection, prepare_secure_connection};

use std::collections::VecDeque;

use rustman_domain::request::{NatsDefinition, NatsSubscriptionDefinition};
use rustman_protocol_api::nats::*;

use crate::{environment::TemplateContext, payloads};

pub fn prepare_connection(
    input: &NatsDefinition,
    context: &TemplateContext,
) -> Result<NatsConfig, String> {
    input.validate_for_save()?;
    if input.security.is_some() {
        return Err("Secure NATS requires scoped preparation; clear security explicitly before using plaintext".into());
    }
    let config = NatsConfig {
        endpoint: context
            .resolve(&input.endpoint)
            .map_err(|e| e.to_string())?,
        timeout_ms: input.timeout_ms,
        security: None,
    };
    config.validate().map_err(|e| e.to_string())?;
    Ok(config)
}

#[derive(Clone, Copy)]
pub enum SendKind {
    Publish,
    Request,
}

pub fn prepare_send(
    input: &NatsDefinition,
    kind: SendKind,
    context: &TemplateContext,
) -> Result<NatsCommand, String> {
    input.validate_for_save()?;
    let resolve = |value: &str| context.resolve(value).map_err(|e| e.to_string());
    let subject = resolve(&input.subject)?;
    let headers = input
        .headers
        .iter()
        .filter(|row| row.enabled)
        .map(|row| Ok((resolve(&row.key)?, resolve(&row.value)?)))
        .collect::<Result<Vec<_>, String>>()?;
    let payload = payloads::prepare(input.payload_encoding, &resolve(&input.payload)?)?;
    let command = match kind {
        SendKind::Publish => NatsCommand::Publish {
            subject,
            reply: if input.reply.is_empty() {
                None
            } else {
                Some(resolve(&input.reply)?)
            },
            headers,
            payload,
        },
        SendKind::Request => {
            if !input.reply.is_empty() {
                return Err(
                    "Clear Reply before Request; the client creates its own reply inbox".into(),
                );
            }
            NatsCommand::Request {
                subject,
                headers,
                payload,
            }
        }
    };
    command.validate().map_err(|e| e.to_string())?;
    Ok(command)
}

pub fn prepare_subscription(
    id: String,
    input: &NatsSubscriptionDefinition,
    context: &TemplateContext,
) -> Result<NatsCommand, String> {
    let command = NatsCommand::Subscribe {
        id,
        subject: context.resolve(&input.subject).map_err(|e| e.to_string())?,
        queue_group: if input.queue_group.is_empty() {
            None
        } else {
            Some(
                context
                    .resolve(&input.queue_group)
                    .map_err(|e| e.to_string())?,
            )
        },
    };
    command.validate().map_err(|e| e.to_string())?;
    Ok(command)
}

/// Exact retained bytes/headers, not lossy text or a complete traffic capture.
#[derive(Default)]
pub struct NatsTranscript {
    messages: VecDeque<NatsMessage>,
    evicted: u64,
}

impl NatsTranscript {
    pub fn messages(&self) -> &VecDeque<NatsMessage> {
        &self.messages
    }
    pub fn evicted(&self) -> u64 {
        self.evicted
    }
    pub fn clear(&mut self) {
        self.messages.clear();
        self.evicted = 0;
    }

    pub fn push(&mut self, message: NatsMessage) -> Result<(), NatsError> {
        if message.payload.len() > MAX_NATS_PAYLOAD
            || message.subject.len() > 256
            || message
                .reply
                .as_ref()
                .is_some_and(|reply| reply.len() > 256)
            || message
                .description
                .as_ref()
                .is_some_and(|text| text.len() > 512)
            || validate_headers(&message.headers).is_err()
        {
            return Err(NatsError::OversizedMessage);
        }
        if self.messages.len() == MAX_NATS_MESSAGES {
            self.messages.pop_front();
            self.evicted = self.evicted.saturating_add(1);
        }
        self.messages.push_back(message);
        Ok(())
    }
}
