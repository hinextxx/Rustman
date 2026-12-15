//! Host injection and terminal cleanup; individual Redis capabilities keep separate lifecycles.
use super::{RedisPubSubService, RedisPublishService, RedisService, RedisWriteService};
use rustman_protocol_api::redis::{
    RedisConnector, RedisError, publication::RedisPublisher, pubsub::RedisSubscriber,
    write::RedisWriter,
};

#[derive(Clone)]
pub struct RedisServices {
    pub reads: RedisService,
    pub subscriptions: RedisPubSubService,
    pub publications: RedisPublishService,
    pub writes: RedisWriteService,
}

impl RedisServices {
    pub fn new(
        reads: impl RedisConnector + 'static,
        subscriptions: impl RedisSubscriber + 'static,
        publications: impl RedisPublisher + 'static,
        writes: impl RedisWriter + 'static,
    ) -> Self {
        Self {
            reads: RedisService::new(reads),
            subscriptions: RedisPubSubService::new(subscriptions),
            publications: RedisPublishService::new(publications),
            writes: RedisWriteService::new(writes),
        }
    }

    pub async fn shutdown(&self) -> Result<(), RedisError> {
        let (reads, subscriptions, publications, writes) = tokio::join!(
            self.reads.shutdown(),
            self.subscriptions.shutdown(),
            self.publications.shutdown(),
            self.writes.shutdown()
        );
        reads.and(subscriptions).and(publications).and(writes)
    }
}
