//! Bounded authoring and local inspection, separate from protocol and persistence policy.
use super::*;
use gpui_kit::component::{
    input::{Editor, EditorState},
    text::TextView,
};
use rustman_application::{
    domain::request::{
        PayloadEncoding, RedisPubSubDefinition, RedisPublicationDefinition, RedisSubscriptionMode,
    },
    protocol::redis::{
        publication::RedisPublishOutcome,
        pubsub::{MAX_REDIS_PUSHES, RedisPush},
    },
    redis::{RedisPublishScope, RedisSubscriptionClient},
};
use std::collections::VecDeque;

mod authoring;
mod operations;
mod view;

struct Receipt {
    sequence: u64,
    message: RedisPush,
}

pub(super) struct PubSubPanel {
    subscription_saved: bool,
    publication_saved: bool,
    mode: RedisSubscriptionMode,
    mode_select: Entity<SelectState<SearchableVec<&'static str>>>,
    channel: Entity<InputState>,
    channel_encoding: SocketEncoding,
    channel_select: Entity<SelectState<SearchableVec<&'static str>>>,
    publish_channel: Entity<InputState>,
    publish_encoding: SocketEncoding,
    publish_select: Entity<SelectState<SearchableVec<&'static str>>>,
    payload: Entity<EditorState>,
    payload_encoding: PayloadEncoding,
    payload_select: Entity<SelectState<SearchableVec<&'static str>>>,
    client: Option<RedisSubscriptionClient>,
    stop: Option<CancellationToken>,
    removal: CancellationToken,
    closing: bool,
    generation: uuid::Uuid,
    job: Option<Task<()>>,
    subscription_status: String,
    subscription_scope: String,
    publish_stop: Option<CancellationToken>,
    publish_generation: uuid::Uuid,
    publish_job: Option<Task<()>>,
    publish_scope: Option<RedisPublishScope>,
    publish_status: String,
    receipts: VecDeque<Receipt>,
    selected: Option<u64>,
    sequence: u64,
    evicted: u64,
}

impl PubSubPanel {
    pub(super) fn busy(&self) -> bool {
        self.stop.is_some() || self.publish_stop.is_some()
    }

    pub(super) fn stop(&mut self) {
        if let Some(stop) = &self.stop {
            self.closing = true;
            self.subscription_status = "Closing subscription; waiting for cleanup...".into();
            stop.cancel();
        }
        if let Some(stop) = &self.publish_stop {
            stop.cancel();
            self.publish_status =
                "Cancelling; a sent publication may already have reached subscribers".into();
        }
    }

    fn clear_receipts(&mut self) {
        self.receipts.clear();
        self.selected = None;
        self.evicted = 0;
    }

    fn receive(&mut self, message: RedisPush) {
        if self.receipts.len() == MAX_REDIS_PUSHES {
            self.receipts.pop_front();
            self.evicted = self.evicted.saturating_add(1);
        }
        self.sequence = self.sequence.wrapping_add(1);
        self.receipts.push_back(Receipt {
            sequence: self.sequence,
            message,
        });
        // Incoming traffic must not move an inspection that is still retained.
        if !self
            .receipts
            .iter()
            .any(|row| Some(row.sequence) == self.selected)
        {
            self.selected = self.receipts.front().map(|row| row.sequence);
        }
    }
}
