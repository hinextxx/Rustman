//! Bounded existing-resource operations; retained ACK authority never leaves this runtime.
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use async_nats::{
    Client,
    jetstream::{
        self,
        consumer::{AckPolicy, PullConsumer},
        context::PublishErrorKind,
        message::{Acker, PublishMessage},
    },
};
use futures_util::StreamExt;
use rustman_protocol_api::nats::*;

struct PendingAck {
    acker: Acker,
    stream: String,
    consumer: String,
    sequence: u64,
    expires: Instant,
}

pub(super) struct Session {
    context: jetstream::Context,
    client: Client,
    session_id: u64,
    next_delivery: u64,
    deadline: Duration,
    pending: HashMap<u64, PendingAck>,
}

impl Session {
    pub(super) fn new(client: Client, session_id: u64, deadline: Duration) -> Self {
        Self {
            context: jetstream::ContextBuilder::new()
                .timeout(deadline)
                .ack_timeout(deadline)
                .max_ack_inflight(1)
                .backpressure_on_inflight(false)
                .concurrency_limit(Some(1))
                .build(client.clone()),
            client,
            session_id,
            next_delivery: 0,
            deadline,
            pending: HashMap::new(),
        }
    }

    pub(super) async fn execute(&mut self, command: NatsCommand) -> Result<NatsOutcome, NatsError> {
        self.pending
            .retain(|_, pending| pending.expires > Instant::now());
        match command {
            NatsCommand::JetStreamPublish {
                stream,
                subject,
                message_id,
                mut headers,
                payload,
            } => {
                headers.push(("Nats-Expected-Stream".into(), stream.clone()));
                if let Some(id) = message_id {
                    headers.push(("Nats-Msg-Id".into(), id));
                }
                let headers =
                    super::worker::outbound_headers(&self.client, headers, payload.len())?;
                let message = PublishMessage::build()
                    .payload(payload.into())
                    .headers(headers);
                let ack = self
                    .context
                    .send_publish(subject, message)
                    .await
                    .map_err(publish_error)?
                    .await
                    .map_err(publish_error)?;
                if ack.stream != stream || ack.sequence == 0 {
                    return Err(NatsError::Transport);
                }
                Ok(NatsOutcome::JetStreamPublished(NatsPublishAck {
                    stream: ack.stream,
                    sequence: ack.sequence,
                    duplicate: ack.duplicate,
                }))
            }
            NatsCommand::JetStreamFetch {
                stream,
                consumer,
                max_messages,
            } => self.fetch(stream, consumer, max_messages).await,
            NatsCommand::JetStreamAck { delivery } => {
                if delivery.session_id != self.session_id {
                    return Err(NatsError::Invalid(
                        "JetStream delivery belongs to another connection",
                    ));
                }
                let pending =
                    self.pending
                        .remove(&delivery.delivery_id)
                        .ok_or(NatsError::Invalid(
                            "JetStream delivery is expired, superseded or already acknowledged",
                        ))?;
                // Consume authority even on uncertain outcomes; the worker closes on IO/timeout.
                pending
                    .acker
                    .double_ack()
                    .await
                    .map_err(|_| NatsError::Transport)?;
                Ok(NatsOutcome::JetStreamAcknowledged(delivery))
            }
            _ => Err(NatsError::Invalid("Not a JetStream operation")),
        }
    }

    async fn fetch(
        &mut self,
        stream: String,
        name: String,
        count: usize,
    ) -> Result<NatsOutcome, NatsError> {
        if self.pending.len() + count > MAX_NATS_DELIVERIES {
            return Err(NatsError::Invalid(
                "Retained delivery limit reached; ACK current deliveries or wait for expiry",
            ));
        }
        let consumer: PullConsumer = self
            .context
            .get_consumer_from_stream(&name, &stream)
            .await
            .map_err(|_| NatsError::JetStreamUnavailable)?;
        let config = &consumer.cached_info().config;
        if config.ack_policy != AckPolicy::Explicit
            || config.ack_wait.is_zero()
            || !config.backoff.is_empty()
        {
            return Err(NatsError::Invalid(
                "JetStream fetch requires an existing explicit-ACK consumer without custom backoff",
            ));
        }
        // Start the local expiry before sending the fetch, not after receipt.
        let expires = Instant::now() + config.ack_wait.min(Duration::from_secs(300));
        let mut batch = consumer
            .fetch()
            .max_messages(count)
            // Empty fetches can end at broker expiry; leave room for lookup and reply transit.
            .expires((self.deadline / 4).min(Duration::from_millis(200)))
            .messages()
            .await
            .map_err(|_| NatsError::Transport)?;
        let mut deliveries = Vec::new();
        while let Some(message) = batch.next().await {
            let message = message.map_err(|_| NatsError::Transport)?;
            if deliveries.len() >= count {
                return Err(NatsError::OversizedMessage);
            }
            let info = message.info().map_err(|_| NatsError::Transport)?;
            if info.stream != stream
                || info.consumer != name
                || info.delivered < 1
                || info.stream_sequence == 0
                || info.consumer_sequence == 0
            {
                return Err(NatsError::Transport);
            }
            self.next_delivery = self.next_delivery.checked_add(1).ok_or(NatsError::Invalid(
                "JetStream delivery identity exhausted; reconnect explicitly",
            ))?;
            let mut delivery = NatsDelivery {
                handle: NatsDeliveryHandle {
                    session_id: self.session_id,
                    delivery_id: self.next_delivery,
                },
                message: super::worker::convert(message.message.clone(), None)?,
                stream: stream.clone(),
                consumer: name.clone(),
                stream_sequence: info.stream_sequence,
                consumer_sequence: info.consumer_sequence,
                delivery_count: info.delivered as u64,
                pending: info.pending,
            };
            // Never expose an ACK inbox as an editable Core publish destination.
            delivery.message.reply = None;
            let (_, acker) = message.split();
            self.pending.retain(|_, pending| {
                !(pending.stream == stream
                    && pending.consumer == name
                    && pending.sequence == delivery.stream_sequence)
            });
            self.pending.insert(
                self.next_delivery,
                PendingAck {
                    acker,
                    stream: stream.clone(),
                    consumer: name.clone(),
                    sequence: delivery.stream_sequence,
                    expires,
                },
            );
            deliveries.push(delivery);
        }
        Ok(NatsOutcome::JetStreamFetched(deliveries))
    }
}

fn publish_error(error: jetstream::context::PublishError) -> NatsError {
    match error.kind() {
        PublishErrorKind::StreamNotFound => NatsError::JetStreamUnavailable,
        PublishErrorKind::MaxAckPending => NatsError::Busy,
        PublishErrorKind::MaxPayloadExceeded => {
            NatsError::Invalid("Message exceeds the server-advertised payload limit")
        }
        PublishErrorKind::TimedOut => NatsError::Timeout,
        _ => NatsError::Transport,
    }
}
