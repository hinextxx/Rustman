//! Retained application payloads. Never truncate bytes and label them original.
use super::*;
use std::{
    collections::VecDeque,
    ops::{Deref, DerefMut},
    sync::Arc,
};

pub(in crate::gui::views::app_view) struct PayloadLogEntry {
    pub mqtt_metadata: Option<rustman_application::protocol::MqttMessageMetadata>,
    pub view: RealtimeLogEntry,
    pub bytes: Option<Arc<[u8]>>,
    pub semantics: &'static str,
}

impl Deref for PayloadLogEntry {
    type Target = RealtimeLogEntry;
    fn deref(&self) -> &Self::Target {
        &self.view
    }
}
impl DerefMut for PayloadLogEntry {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.view
    }
}

pub(in crate::gui::views::app_view) fn push(
    logs: &mut VecDeque<PayloadLogEntry>,
    source: impl Into<String>,
    message: impl Into<String>,
    destination: Option<String>,
    bytes: Option<Vec<u8>>,
    semantics: &'static str,
) {
    use crate::gui::retention::{LOG_BYTES, LOG_ROWS, clip_text, trim_oldest};
    let mut entry = PayloadLogEntry {
        mqtt_metadata: None,
        view: RealtimeLogEntry {
            time: chrono::Local::now().format("%H:%M:%S").to_string(),
            source: clip_text(source.into()),
            message: clip_text(message.into()),
            destination: destination.map(clip_text),
            expanded: false,
        },
        bytes: bytes.map(Arc::from),
        semantics,
    };
    if retained_size(&entry) > LOG_BYTES {
        entry.bytes = None;
        entry.semantics = "payload-omitted";
        entry.view.message = "Payload omitted: entry exceeds the 2 MiB traffic budget; original-byte export is unavailable.".into();
    }
    logs.push_back(entry);
    trim_oldest(logs, LOG_ROWS, LOG_BYTES, retained_size);
}

fn retained_size(entry: &PayloadLogEntry) -> usize {
    entry.time.len()
        + entry.source.len()
        + entry.message.len()
        + entry.destination.as_ref().map_or(0, String::len)
        + entry.bytes.as_ref().map_or(0, |bytes| bytes.len())
}
