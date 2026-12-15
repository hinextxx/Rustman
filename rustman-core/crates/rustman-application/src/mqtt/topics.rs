//! Observed receive-side metadata, never a broker-wide topic inventory.
use rustman_protocol_api::MqttMessageMetadata;
use std::collections::VecDeque;

#[derive(Clone)]
pub struct ObservedTopic {
    pub topic: String,
    pub messages: u64,
    pub last_payload_bytes: usize,
    pub last_received: String,
    pub metadata: MqttMessageMetadata,
}

#[derive(Default)]
pub struct ObservedTopics {
    rows: VecDeque<ObservedTopic>,
    pub omitted: u64,
}

impl ObservedTopics {
    pub fn rows(&self) -> &VecDeque<ObservedTopic> {
        &self.rows
    }
    pub fn observe(
        &mut self,
        topic: &str,
        payload_bytes: usize,
        metadata: MqttMessageMetadata,
        received: String,
    ) {
        if topic.is_empty() || topic.len() > 1024 || received.len() > 64 {
            self.omitted = self.omitted.saturating_add(1);
            return;
        }
        let existing = self
            .rows
            .iter()
            .position(|row| row.topic == topic)
            .and_then(|index| self.rows.remove(index));
        let messages = existing.map_or(1, |row| row.messages.saturating_add(1));
        self.rows.push_back(ObservedTopic {
            topic: topic.into(),
            messages,
            last_payload_bytes: payload_bytes,
            last_received: received,
            metadata,
        });
        let mut bytes = self
            .rows
            .iter()
            .map(|row| row.topic.len() + row.last_received.len())
            .sum::<usize>();
        while self.rows.len() > 256 || bytes > 128 * 1024 {
            if let Some(row) = self.rows.pop_front() {
                bytes -= row.topic.len() + row.last_received.len();
                self.omitted = self.omitted.saturating_add(1);
            }
        }
    }
}
