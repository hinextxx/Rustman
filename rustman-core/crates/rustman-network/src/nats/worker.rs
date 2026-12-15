use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use async_nats::{Client, Event, HeaderMap, Subscriber};
use futures_util::{FutureExt, StreamExt, future::select_all};
use rustman_protocol_api::nats::*;
use tokio::sync::{mpsc, oneshot, watch};
use tokio_util::sync::CancellationToken;

use super::Pending;

struct Subscription {
    generation: u64,
    reader: Subscriber,
}

pub(super) async fn run(
    session_id: u64,
    config: NatsConfig,
    mut commands: mpsc::Receiver<Pending>,
    messages: mpsc::Sender<NatsMessage>,
    stop: CancellationToken,
    state: &watch::Sender<NatsState>,
    ready: oneshot::Sender<Result<(), NatsError>>,
) -> Result<(), NatsError> {
    let deadline = Duration::from_millis(config.timeout_ms.into());
    let (failed, mut failure) = watch::channel(None);
    let first = Arc::new(AtomicBool::new(true));
    let options = match super::security::options(&config) {
        Ok(options) => options,
        Err(error) => {
            let _ = ready.send(Err(error.clone()));
            return Err(error);
        }
    };
    let options = options
        .name("Rustman NATS")
        .connection_timeout(deadline)
        .request_timeout(Some(deadline))
        .client_capacity(16)
        .subscription_capacity(8)
        .reconnect_to_server_callback(move |_, _| {
            let initial = first.swap(false, Ordering::AcqRel);
            async move {
                if initial {
                    None
                } else {
                    std::future::pending().await
                }
            }
        })
        .event_callback(move |event| {
            let failed = failed.clone();
            async move {
                let error = match event {
                    Event::Disconnected | Event::Closed => NatsError::Closed,
                    Event::SlowConsumer(_) => NatsError::SlowConsumer,
                    Event::ServerError(_) | Event::ClientError(_) => NatsError::Transport,
                    _ => return,
                };
                failed.send_if_modified(|current| {
                    if current.is_none() {
                        *current = Some(error);
                        true
                    } else {
                        false
                    }
                });
            }
        });
    let connected = tokio::select! {
        biased;
        _ = stop.cancelled() => Err(NatsError::Cancelled),
        result = tokio::time::timeout(deadline, options.connect(config.endpoint)) => {
            result.map_err(|_| NatsError::Timeout).and_then(|result| result.map_err(|error| super::security::connection_error(error.kind())))
        }
    };
    let client = match connected {
        Ok(client) => client,
        Err(error) => {
            let _ = ready.send(Err(error.clone()));
            return Err(error);
        }
    };
    state.send_replace(NatsState::Connected);
    if ready.send(Ok(())).is_err() {
        return Ok(());
    }
    let mut subscriptions = HashMap::new();
    let mut generation = 0u64;
    let mut jetstream = super::jetstream::Session::new(client.clone(), session_id, deadline);
    loop {
        if let Some(error) = failure.borrow().clone() {
            return Err(error);
        }
        tokio::select! {
            biased;
            _ = stop.cancelled() => return Ok(()),
            _ = messages.closed() => return Ok(()),
            _ = failure.changed() => return Err(failure.borrow().clone().unwrap_or(NatsError::Closed)),
            pending = commands.recv() => {
                let Some(pending) = pending else { return Ok(()); };
                if pending.reply.is_closed() { return Ok(()); }
                let result = tokio::select! {
                    biased;
                    _ = stop.cancelled() => return Ok(()),
                    _ = failure.changed() => Err(failure.borrow().clone().unwrap_or(NatsError::Closed)),
                    result = tokio::time::timeout(deadline, async {
                        match pending.command {
                            command @ (NatsCommand::JetStreamPublish { .. } | NatsCommand::JetStreamFetch { .. } | NatsCommand::JetStreamAck { .. }) => jetstream.execute(command).await,
                            command => execute(session_id, &client, &mut subscriptions, &mut generation, command).await,
                        }
                    }) => {
                        result.unwrap_or(Err(NatsError::Timeout))
                    }
                };
                let fatal = match &result {
                    Err(NatsError::Invalid(_) | NatsError::NoResponders | NatsError::Busy | NatsError::JetStreamUnavailable) | Ok(_) => None,
                    Err(error) => Some(error.clone()),
                };
                if pending.reply.send(result).is_err() { return Ok(()); }
                if let Some(error) = fatal { return Err(error); }
            }
            (id, message) = next_message(session_id, &mut subscriptions) => {
                let message = message.ok_or(NatsError::Closed)?;
                let message = convert(message, Some(id))?;
                messages.try_send(message).map_err(|_| NatsError::SlowConsumer)?;
            }
        }
    }
}

async fn next_message(
    session_id: u64,
    subscriptions: &mut HashMap<String, Subscription>,
) -> (NatsSubscription, Option<async_nats::Message>) {
    if subscriptions.is_empty() {
        return std::future::pending().await;
    }
    let reads = subscriptions.iter_mut().map(|(id, sub)| {
        async move {
            (
                NatsSubscription {
                    session_id,
                    id: id.clone(),
                    generation: sub.generation,
                },
                sub.reader.next().await,
            )
        }
        .boxed()
    });
    select_all(reads).await.0
}

async fn execute(
    session_id: u64,
    client: &Client,
    subscriptions: &mut HashMap<String, Subscription>,
    generation: &mut u64,
    command: NatsCommand,
) -> Result<NatsOutcome, NatsError> {
    match command {
        NatsCommand::Subscribe {
            id,
            subject,
            queue_group,
        } => {
            if subscriptions.contains_key(&id) || subscriptions.len() >= MAX_NATS_SUBSCRIPTIONS {
                return Err(NatsError::Invalid(
                    "Duplicate subscription ID or subscription limit reached",
                ));
            }
            *generation = generation.checked_add(1).ok_or(NatsError::Invalid(
                "Subscription generation exhausted; reconnect explicitly",
            ))?;
            let sub = match queue_group {
                Some(queue) => client.queue_subscribe(subject, queue).await,
                None => client.subscribe(subject).await,
            }
            .map_err(|_| NatsError::Transport)?;
            client.flush().await.map_err(|_| NatsError::Transport)?;
            subscriptions.insert(
                id.clone(),
                Subscription {
                    generation: *generation,
                    reader: sub,
                },
            );
            Ok(NatsOutcome::Subscribed(NatsSubscription {
                session_id,
                id,
                generation: *generation,
            }))
        }
        NatsCommand::Unsubscribe { subscription } => {
            if subscription.session_id != session_id
                || !subscriptions
                    .get(&subscription.id)
                    .is_some_and(|s| s.generation == subscription.generation)
            {
                return Err(NatsError::Invalid(
                    "Subscription is missing or belongs to an older generation",
                ));
            }
            let mut sub = subscriptions
                .remove(&subscription.id)
                .ok_or(NatsError::Invalid("Subscription ID not found"))?;
            sub.reader
                .unsubscribe()
                .await
                .map_err(|_| NatsError::Transport)?;
            client.flush().await.map_err(|_| NatsError::Transport)?;
            Ok(NatsOutcome::Unsubscribed)
        }
        NatsCommand::Publish {
            subject,
            reply,
            headers,
            payload,
        } => {
            let headers = outbound_headers(client, headers, payload.len())?;
            match reply {
                Some(reply) => {
                    client
                        .publish_with_reply_and_headers(subject, reply, headers, payload.into())
                        .await
                }
                None => {
                    client
                        .publish_with_headers(subject, headers, payload.into())
                        .await
                }
            }
            .map_err(|_| NatsError::Transport)?;
            client.flush().await.map_err(|_| NatsError::Transport)?;
            Ok(NatsOutcome::Published)
        }
        NatsCommand::Request {
            subject,
            headers,
            payload,
        } => {
            let headers = outbound_headers(client, headers, payload.len())?;
            let message = client
                .request_with_headers(subject, headers, payload.into())
                .await
                .map_err(|e| match e.kind() {
                    async_nats::RequestErrorKind::NoResponders => NatsError::NoResponders,
                    async_nats::RequestErrorKind::TimedOut => NatsError::Timeout,
                    _ => NatsError::Transport,
                })?;
            Ok(NatsOutcome::Reply(convert(message, None)?))
        }
        NatsCommand::JetStreamPublish { .. }
        | NatsCommand::JetStreamFetch { .. }
        | NatsCommand::JetStreamAck { .. } => {
            unreachable!("JetStream commands are dispatched to their session owner")
        }
    }
}

pub(super) fn outbound_headers(
    client: &Client,
    headers: Vec<(String, String)>,
    payload_len: usize,
) -> Result<HeaderMap, NatsError> {
    // Include serialized header framing in the server-advertised payload admission.
    let header_bytes = 12
        + headers
            .iter()
            .map(|(k, v)| k.len() + v.len() + 4)
            .sum::<usize>();
    if payload_len + header_bytes > client.max_payload() {
        return Err(NatsError::Invalid(
            "Message exceeds the server-advertised payload limit",
        ));
    }
    let mut result = HeaderMap::new();
    for (key, value) in headers {
        let key = key
            .parse::<async_nats::HeaderName>()
            .map_err(|_| NatsError::Invalid("Invalid header name"))?;
        let value = value
            .parse::<async_nats::HeaderValue>()
            .map_err(|_| NatsError::Invalid("Invalid header value"))?;
        result.append(key, value);
    }
    Ok(result)
}

pub(super) fn convert(
    message: async_nats::Message,
    subscription: Option<NatsSubscription>,
) -> Result<NatsMessage, NatsError> {
    if message.payload.len() > MAX_NATS_PAYLOAD
        || message.subject.len() > 256
        || message.reply.as_ref().is_some_and(|s| s.len() > 256)
        || message.description.as_ref().is_some_and(|s| s.len() > 1024)
    {
        return Err(NatsError::OversizedMessage);
    }
    let mut headers = Vec::new();
    let mut bytes = 0usize;
    if let Some(values) = message.headers {
        for (name, values) in values.iter() {
            let name: &str = name.as_ref();
            for value in values {
                bytes = bytes
                    .saturating_add(name.len())
                    .saturating_add(value.as_str().len())
                    .saturating_add(4);
                if headers.len() >= MAX_NATS_HEADERS || bytes > MAX_NATS_HEADER_BYTES {
                    return Err(NatsError::OversizedMessage);
                }
                headers.push((name.to_owned(), value.as_str().to_owned()));
            }
        }
    }
    Ok(NatsMessage {
        subscription,
        subject: message.subject.to_string(),
        reply: message.reply.map(|s| s.to_string()),
        headers,
        payload: message.payload.to_vec(),
        status: message.status.map(|s| s.as_u16()),
        description: message.description,
    })
}
