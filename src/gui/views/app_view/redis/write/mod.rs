//! Write authoring and presentation only; application review owns execution authority.
use super::*;
use gpui_kit::component::{
    input::{Editor, EditorState},
    text::TextView,
};
use rustman_application::{
    domain::request::{
        PayloadEncoding, RedisWriteCondition, RedisWriteDefinition, RedisWriteExpiry,
    },
    protocol::redis::write::{RedisSetCondition, RedisSetExpiry, RedisWriteOutcome},
    redis::{RedisWriteReview, RedisWriteScope},
};

mod authoring;
mod review;
mod view;

pub(super) struct WritePanel {
    saved: bool,
    key: Entity<InputState>,
    key_encoding: SocketEncoding,
    key_select: Entity<SelectState<SearchableVec<&'static str>>>,
    value: Entity<EditorState>,
    value_encoding: PayloadEncoding,
    value_select: Entity<SelectState<SearchableVec<&'static str>>>,
    condition: RedisWriteCondition,
    condition_select: Entity<SelectState<SearchableVec<&'static str>>>,
    expiry: RedisWriteExpiry,
    expiry_select: Entity<SelectState<SearchableVec<&'static str>>>,
    expiry_ms: Entity<InputState>,
    reviewing: bool,
    stop: Option<CancellationToken>,
    generation: uuid::Uuid,
    job: Option<Task<()>>,
    status: String,
    scope: Option<RedisWriteScope>,
}

impl WritePanel {
    pub(super) fn busy(&self) -> bool {
        self.reviewing || self.pending()
    }
    pub(super) fn pending(&self) -> bool {
        self.stop.is_some()
    }
    pub(super) fn stop(&mut self) {
        if self.reviewing {
            self.reviewing = false;
            self.generation = uuid::Uuid::new_v4();
            if let Some(stop) = self.stop.take() {
                stop.cancel();
            }
            self.status = tr("SET review cancelled. Nothing sent.").into();
            return;
        }
        if let Some(stop) = &self.stop {
            stop.cancel();
            self.status = "Cancelling; an admitted SET may already have changed the key".into();
        }
    }
}

fn condition_label(condition: RedisWriteCondition) -> &'static str {
    match condition {
        RedisWriteCondition::IfAbsent => "Create only (NX)",
        RedisWriteCondition::IfPresent => "Replace existing (XX)",
        RedisWriteCondition::Always => "Create or replace",
    }
}

fn expiry_label(expiry: RedisWriteExpiry) -> &'static str {
    match expiry {
        RedisWriteExpiry::Keep => "Keep existing TTL",
        RedisWriteExpiry::Persistent => "Remove expiry",
        RedisWriteExpiry::AfterMillis => "Expire after (ms)",
    }
}

fn scope_text(scope: &RedisWriteScope) -> String {
    let condition = match scope.condition {
        RedisSetCondition::IfAbsent => "NX - create only; no change if the key exists",
        RedisSetCondition::IfPresent => "XX - replace only if the key exists",
        RedisSetCondition::Always => "Create or replace",
    };
    let expiry = match scope.expiry {
        RedisSetExpiry::Keep => "Keep existing TTL; a new key has no expiry".into(),
        RedisSetExpiry::Persistent => "Remove any existing expiry".into(),
        RedisSetExpiry::AfterMillis(ms) => format!("Expire {ms} ms after SET"),
    };
    format!(
        "Endpoint / database: {}\nCondition: {condition}\nExpiry: {expiry}\nValue: {} bytes\nKey\n{}",
        scope.endpoint,
        scope.value_bytes,
        response::bytes_preview(&scope.key)
    )
}
