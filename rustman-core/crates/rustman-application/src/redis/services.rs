//! Host injection and terminal cleanup; individual Redis capabilities keep separate lifecycles.
use super::{
    security::Owner, PreparedRedisPublication, RedisClient, RedisCredentials, RedisPubSubService,
    RedisPublishService, RedisService, RedisSubscriptionClient, RedisSubscriptionInbox,
    RedisWriteReview, RedisWriteService,
};
use crate::{
    environment::TemplateContext,
    preparation::{ArtifactReader, PreparationOptions},
};
use rustman_domain::request::RedisDefinition;
use rustman_protocol_api::redis::{
    publication::RedisPublisher, pubsub::RedisSubscriber, write::RedisWriter, RedisConnector,
    RedisError,
};
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

#[derive(Clone)]
pub struct RedisServices {
    pub reads: RedisService,
    pub subscriptions: RedisPubSubService,
    pub publications: RedisPublishService,
    pub writes: RedisWriteService,
    pub credentials: RedisCredentials,
    owner: Arc<Owner>,
}

impl RedisServices {
    pub fn new(
        reads: impl RedisConnector + 'static,
        subscriptions: impl RedisSubscriber + 'static,
        publications: impl RedisPublisher + 'static,
        writes: impl RedisWriter + 'static,
    ) -> Self {
        Self::configured(reads, subscriptions, publications, writes, None)
    }

    pub fn with_artifacts(
        reads: impl RedisConnector + 'static,
        subscriptions: impl RedisSubscriber + 'static,
        publications: impl RedisPublisher + 'static,
        writes: impl RedisWriter + 'static,
        artifacts: impl ArtifactReader + 'static,
    ) -> Self {
        Self::configured(
            reads,
            subscriptions,
            publications,
            writes,
            Some(Arc::new(artifacts)),
        )
    }

    fn configured(
        reads: impl RedisConnector + 'static,
        subscriptions: impl RedisSubscriber + 'static,
        publications: impl RedisPublisher + 'static,
        writes: impl RedisWriter + 'static,
        artifacts: Option<Arc<dyn ArtifactReader>>,
    ) -> Self {
        let credentials = RedisCredentials::default();
        Self {
            reads: RedisService::new(reads),
            subscriptions: RedisPubSubService::new(subscriptions),
            publications: RedisPublishService::new(publications),
            writes: RedisWriteService::new(writes),
            credentials: credentials.clone(),
            owner: Arc::new(Owner {
                credentials,
                artifacts,
            }),
        }
    }

    pub async fn connect_definition(
        &self,
        input: &RedisDefinition,
        context: &TemplateContext,
        options: &PreparationOptions,
        cancellation: CancellationToken,
    ) -> Result<RedisClient, String> {
        let config = self
            .owner
            .prepare(input, context, options, &cancellation)
            .await?;
        self.reads
            .connect_prepared(config, cancellation)
            .await
            .map_err(|error| error.to_string())
    }

    pub async fn subscribe_definition(
        &self,
        input: &RedisDefinition,
        context: &TemplateContext,
        options: &PreparationOptions,
        cancellation: CancellationToken,
    ) -> Result<(RedisSubscriptionClient, RedisSubscriptionInbox), String> {
        let binding = super::prepare_subscription(input, context)?;
        let config = self
            .owner
            .prepare(input, context, options, &cancellation)
            .await?;
        self.subscriptions
            .subscribe_prepared(config, binding, cancellation)
            .await
            .map_err(|error| error.to_string())
    }

    pub async fn review_write(
        &self,
        input: &RedisDefinition,
        context: &TemplateContext,
        options: &PreparationOptions,
        cancellation: CancellationToken,
    ) -> Result<RedisWriteReview, String> {
        let config = self
            .owner
            .prepare(input, context, options, &cancellation)
            .await?;
        self.writes.review_prepared(input, context, config)
    }

    pub async fn prepare_publication(
        &self,
        input: &RedisDefinition,
        context: &TemplateContext,
        options: &PreparationOptions,
        cancellation: CancellationToken,
    ) -> Result<PreparedRedisPublication, String> {
        let config = self
            .owner
            .prepare(input, context, options, &cancellation)
            .await?;
        self.publications.prepare(input, context, config)
    }

    pub async fn shutdown(&self) -> Result<(), RedisError> {
        self.owner.credentials.shutdown();
        let (reads, subscriptions, publications, writes) = tokio::join!(
            self.reads.shutdown(),
            self.subscriptions.shutdown(),
            self.publications.shutdown(),
            self.writes.shutdown()
        );
        reads.and(subscriptions).and(publications).and(writes)
    }
}
