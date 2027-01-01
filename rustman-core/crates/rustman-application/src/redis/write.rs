//! Frozen, owner-bound, single-use SET review; preparation never opens a connection.
use super::one_shot::OperationOwner;
use crate::{environment::TemplateContext, payloads, sockets::SocketEncodingExt};
use rustman_domain::request::{
    RedisDefinition, RedisSecuritySelection, RedisWriteCondition, RedisWriteExpiry,
    MAX_REDIS_PUBLICATION_INPUT,
};
use rustman_protocol_api::redis::{write::*, RedisConfig, RedisError};
use std::{
    sync::{Arc, Weak},
    time::{Duration, Instant},
};
use tokio_util::sync::CancellationToken;

const REVIEW_LIFETIME: Duration = Duration::from_secs(120);

pub struct RedisWriteReview {
    owner: Weak<()>,
    created: Instant,
    config: RedisConfig,
    command: RedisSet,
    selection: Option<RedisSecuritySelection>,
}

impl std::fmt::Debug for RedisWriteReview {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RedisWriteReview").finish_non_exhaustive()
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct RedisWriteScope {
    pub endpoint: String,
    pub key: Vec<u8>,
    pub value_bytes: usize,
    pub condition: RedisSetCondition,
    pub expiry: RedisSetExpiry,
}

impl RedisWriteReview {
    pub fn scope(&self) -> RedisWriteScope {
        RedisWriteScope {
            endpoint: self.config.endpoint.clone(),
            key: self.command.key.clone(),
            value_bytes: self.command.value.len(),
            condition: self.command.condition,
            expiry: self.command.expiry,
        }
    }

    pub fn value(&self) -> &[u8] {
        &self.command.value
    }

    pub fn remaining(&self) -> Duration {
        REVIEW_LIFETIME.saturating_sub(self.created.elapsed())
    }

    /// Recheck the displayed authority without reopening artifacts or taking
    /// a fresh credential snapshot. Replacement invalidates this frozen review.
    pub fn matches(&self, input: &RedisDefinition, context: &TemplateContext) -> bool {
        self.selection == input.security
            && !self.remaining().is_zero()
            && self.config.address().is_ok()
            && super::security::resolve(input, context).is_ok_and(|(endpoint, timeout_ms)| {
                endpoint == self.config.endpoint && timeout_ms == self.config.timeout_ms
            })
            && RedisWriteService::command(input, context).is_ok_and(|command| {
                command.key == self.command.key
                    && command.value == self.command.value
                    && command.condition == self.command.condition
                    && command.expiry == self.command.expiry
            })
    }
}

pub struct RedisWriteObservation {
    pub scope: RedisWriteScope,
    pub outcome: RedisWriteOutcome,
    pub elapsed: Duration,
}

#[derive(Clone)]
pub struct RedisWriteService(Arc<Inner>);

struct Inner {
    writer: Arc<dyn RedisWriter>,
    identity: Arc<()>,
    operations: OperationOwner,
}

impl RedisWriteService {
    pub fn new(writer: impl RedisWriter + 'static) -> Self {
        Self(Arc::new(Inner {
            writer: Arc::new(writer),
            identity: Arc::new(()),
            operations: OperationOwner::default(),
        }))
    }

    pub fn review(
        &self,
        input: &RedisDefinition,
        context: &TemplateContext,
    ) -> Result<RedisWriteReview, String> {
        self.review_prepared(input, context, super::prepare_connection(input, context)?)
    }

    pub(super) fn review_prepared(
        &self,
        input: &RedisDefinition,
        context: &TemplateContext,
        config: RedisConfig,
    ) -> Result<RedisWriteReview, String> {
        if self.0.operations.is_closed() {
            return Err("Redis write owner is closed".into());
        }
        let command = Self::command(input, context)?;
        config.address().map_err(|error| error.to_string())?;
        Ok(RedisWriteReview {
            owner: Arc::downgrade(&self.0.identity),
            created: Instant::now(),
            config,
            command,
            selection: input.security.clone(),
        })
    }

    fn command(input: &RedisDefinition, context: &TemplateContext) -> Result<RedisSet, String> {
        let draft = input
            .write
            .as_ref()
            .ok_or("Configure an explicit single-key write first")?;
        let key = context.resolve(&draft.key).map_err(|e| e.to_string())?;
        let value = context.resolve(&draft.value).map_err(|e| e.to_string())?;
        if key.len() > 4096 || value.len() > MAX_REDIS_PUBLICATION_INPUT {
            return Err("Resolved write exceeds key or value input limits".into());
        }
        let expiry = match draft.expiry {
            RedisWriteExpiry::Keep => RedisSetExpiry::Keep,
            RedisWriteExpiry::Persistent => RedisSetExpiry::Persistent,
            RedisWriteExpiry::AfterMillis => RedisSetExpiry::AfterMillis(
                context
                    .resolve(&draft.expiry_ms)
                    .map_err(|e| e.to_string())?
                    .parse()
                    .map_err(|_| "Expiry must be positive whole milliseconds up to 4294967295")?,
            ),
        };
        let command = RedisSet {
            key: draft.key_encoding.decode(&key).map_err(|e| e.to_string())?,
            value: payloads::prepare(draft.value_encoding, &value)?,
            condition: match draft.condition {
                RedisWriteCondition::Always => RedisSetCondition::Always,
                RedisWriteCondition::IfAbsent => RedisSetCondition::IfAbsent,
                RedisWriteCondition::IfPresent => RedisSetCondition::IfPresent,
            },
            expiry,
        };
        command.validate().map_err(|e| e.to_string())?;
        Ok(command)
    }

    /// Consumes the exact displayed review. A failed or uncertain commit cannot be replayed.
    pub async fn commit(
        &self,
        review: RedisWriteReview,
        cancellation: CancellationToken,
    ) -> Result<RedisWriteObservation, RedisError> {
        if !Weak::ptr_eq(&review.owner, &Arc::downgrade(&self.0.identity))
            || review.remaining().is_zero()
        {
            return Err(RedisError::Invalid(
                "Write review is expired or belongs to another owner; review again",
            ));
        }
        let writer = self.0.writer.clone();
        self.0
            .operations
            .run(cancellation, move |attempt| async move {
                review.config.address()?;
                let scope = review.scope();
                let started = Instant::now();
                let outcome = writer.set(review.config, review.command, attempt).await?;
                Ok(RedisWriteObservation {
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
