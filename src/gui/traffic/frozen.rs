//! Immutable retained traffic, independent of any live queue or request selection.
use super::{TrafficQuery, TrafficRow};

pub(crate) struct FrozenRow {
    time: String,
    source: String,
    destination: Option<String>,
    message: String,
    bytes: Option<Vec<u8>>,
    semantics: &'static str,
    mqtt_metadata: Option<rustman_application::protocol::MqttMessageMetadata>,
}

impl FrozenRow {
    pub(crate) fn view(&self) -> TrafficRow<'_> {
        TrafficRow {
            time: &self.time,
            source: &self.source,
            destination: self.destination.as_deref(),
            message: &self.message,
            bytes: self.bytes.as_deref(),
            semantics: self.semantics,
            mqtt_metadata: self.mqtt_metadata,
        }
    }
}

pub(crate) struct FrozenTraffic {
    pub rows: Vec<FrozenRow>,
    pub captured_at: String,
    pub skipped: usize,
    pub retained_bytes: usize,
}

impl FrozenTraffic {
    pub(crate) fn export(&self, protocol: &str) -> Result<Vec<u8>, String> {
        super::export_snapshot_at(protocol, &self.captured_at, Some(self.skipped), self.rows.iter().map(FrozenRow::view))
    }
    pub(crate) fn capture<'a>(rows: impl IntoIterator<Item = TrafficRow<'a>>) -> Self {
        let mut snapshot = Self {
            rows: vec![],
            captured_at: chrono::Utc::now().to_rfc3339(),
            skipped: 0,
            retained_bytes: 0,
        };
        for row in rows {
            let size = row
                .time
                .len()
                .saturating_add(row.source.len())
                .saturating_add(row.message.len())
                .saturating_add(row.destination.map_or(0, str::len))
                .saturating_add(row.bytes.map_or(0, <[u8]>::len));
            if snapshot.rows.len() >= 1000
                || snapshot.retained_bytes.saturating_add(size) > 2 * 1024 * 1024
            {
                snapshot.skipped += 1;
                continue;
            }
            snapshot.retained_bytes += size;
            snapshot.rows.push(FrozenRow {
                time: row.time.into(),
                source: row.source.into(),
                destination: row.destination.map(str::to_owned),
                message: row.message.into(),
                bytes: row.bytes.map(<[u8]>::to_vec),
                semantics: row.semantics,
                mqtt_metadata: row.mqtt_metadata,
            });
        }
        snapshot
    }
    pub(crate) fn matching(&self, query: &TrafficQuery) -> Vec<usize> {
        self.rows
            .iter()
            .enumerate()
            .filter_map(|(index, row)| query.matches(&row.view()).then_some(index))
            .collect()
    }
}
