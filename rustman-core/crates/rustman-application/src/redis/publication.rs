//! Immutable publication preparation and bounded, cancellation-safe application admission.
use super::one_shot::OperationOwner;
use crate::{environment::TemplateContext, payloads, sockets::SocketEncodingExt};
use rustman_domain::request::{MAX_REDIS_PUBLICATION_INPUT, RedisDefinition};
use rustman_protocol_api::redis::{publication::*, *};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use tokio_util::sync::CancellationToken;

pub struct PreparedRedisPublication {
    config: RedisConfig,
    publication: RedisPublication,
}

#[derive(Clone, PartialEq, Eq)]
pub struct RedisPublishScope {
    pub endpoint: String,
    pub channel: Vec<u8>,
    pub payload_bytes: usize,
}

impl PreparedRedisPublication {
    pub fn scope(&self) -> RedisPublishScope {
        RedisPublishScope {
            endpoint: self.config.endpoint.clone(),
            channel: self.publication.channel.clone(),
            payload_bytes: self.publication.payload.len(),
        }
    }
}

pub struct RedisPublishObservation {
    pub scope: RedisPublishScope,
    pub outcome: RedisPublishOutcome,
    pub elapsed: Duration,
}

pub fn prepare_publication(
    input: &RedisDefinition,
    context: &TemplateContext,
) -> Result<PreparedRedisPublication, String> {
    let config = super::prepare_connection(input, context)?;
    let draft = input
        .publication
        .as_ref()
        .ok_or("Configure an explicit Redis publication first")?;
    let channel = context
        .resolve(&draft.channel)
        .map_err(|error| error.to_string())?;
    let payload = context
        .resolve(&draft.payload)
        .map_err(|error| error.to_string())?;
    if channel.len() > 4096 || payload.len() > MAX_REDIS_PUBLICATION_INPUT {
        return Err("Resolved publication exceeds channel or payload input limits".into());
    }
    let publication = RedisPublication {
        channel: draft
            .channel_encoding
            .decode(&channel)
            .map_err(|error| error.to_string())?,
        payload: payloads::prepare(draft.payload_encoding, &payload)?,
    };
    publication.validate().map_err(|error| error.to_string())?;
    Ok(PreparedRedisPublication {
        config,
        publication,
    })
}

#[derive(Clone)]
pub struct RedisPublishService(Arc<Inner>);

struct Inner {
    publisher: Arc<dyn RedisPublisher>,
    operations: OperationOwner,
}

impl RedisPublishService {
    pub fn new(publisher: impl RedisPublisher + 'static) -> Self {
        Self(Arc::new(Inner {
            publisher: Arc::new(publisher),
            operations: OperationOwner::default(),
        }))
    }

    pub async fn publish(
        &self,
        prepared: PreparedRedisPublication,
        cancellation: CancellationToken,
    ) -> Result<RedisPublishObservation, RedisError> {
        let publisher = self.0.publisher.clone();
        self.0
            .operations
            .run(cancellation, move |attempt| async move {
                let scope = prepared.scope();
                let started = Instant::now();
                let outcome = publisher
                    .publish(prepared.config, prepared.publication, attempt)
                    .await?;
                Ok(RedisPublishObservation {
                    scope,
                    outcome,
                    elapsed: started.elapsed(),
                })
            })
            .await
    }

    pub async fn shutdown(&self) -> Result<(), RedisError> {
        self.0.operations.shutdown().await
    }
}
