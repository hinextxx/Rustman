//! Exact, bounded comparisons of cached snapshots; never reads or writes devices.
use super::{MAX_CAPTURE_BYTES, MAX_CAPTURE_ROWS, ValueCapture};
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{self, Write},
    sync::Arc,
};

#[derive(Clone, Serialize)]
// Independent comparison dimensions can change simultaneously; this is not a state machine.
#[allow(clippy::struct_excessive_bools)]
pub struct RowDifference {
    pub id: String,
    pub before: Option<usize>,
    pub after: Option<usize>,
    pub definition_changed: bool,
    pub value_changed: bool,
    pub status_changed: bool,
    pub timestamps_changed: bool,
}
impl RowDifference {
    pub fn label(&self) -> &'static str {
        match (self.before, self.after) {
            (None, _) => "Added",
            (_, None) => "Removed",
            _ if self.definition_changed => "Definition changed",
            _ if self.value_changed => "Value changed",
            _ if self.status_changed => "Status changed",
            _ if self.timestamps_changed => "Timestamp only",
            _ => "Unchanged",
        }
    }
}
pub struct ValueComparison {
    pub baseline: Arc<ValueCapture>,
    pub current: Arc<ValueCapture>,
    pub rows: Vec<RowDifference>,
}

struct Limited {
    bytes: Vec<u8>,
    limit: usize,
}
impl Write for Limited {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() > self.limit.saturating_sub(self.bytes.len()) {
            return Err(io::Error::other(
                "Snapshot comparison exceeds its bounded output budget",
            ));
        }
        self.bytes.extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
fn encode(value: &impl Serialize, limit: usize) -> Result<Vec<u8>, String> {
    let mut output = Limited {
        bytes: vec![],
        limit,
    };
    serde_json::to_writer(&mut output, value).map_err(|e| e.to_string())?;
    Ok(output.bytes)
}
fn validate(capture: &ValueCapture) -> Result<(), String> {
    if capture.rows.is_empty()
        || capture.rows.len() > MAX_CAPTURE_ROWS
        || capture.source_id.is_empty()
        || capture.protocol.is_empty()
        || !matches!(capture.scope, super::ValueScope::All)
    {
        return Err("Snapshot identity or row count is invalid".into());
    }
    let mut ids = BTreeSet::new();
    for row in &capture.rows {
        if row.id.is_empty() || !ids.insert(&row.id) {
            return Err("Snapshot point identities must be nonempty and unique".into());
        }
    }
    encode(capture, MAX_CAPTURE_BYTES)?;
    Ok(())
}
impl ValueComparison {
    /// # Errors
    /// Rejects differing protocol/list identities, duplicate rows and oversized captures.
    pub fn between(
        baseline: Arc<ValueCapture>,
        current: Arc<ValueCapture>,
    ) -> Result<Self, String> {
        validate(&baseline)?;
        validate(&current)?;
        if baseline.protocol != current.protocol || baseline.source_id != current.source_id {
            return Err(
                "Choose the same protocol and point list/monitor group as the baseline".into(),
            );
        }
        let old: BTreeMap<_, _> = baseline
            .rows
            .iter()
            .enumerate()
            .map(|(i, row)| (row.id.clone(), i))
            .collect();
        let new: BTreeMap<_, _> = current
            .rows
            .iter()
            .enumerate()
            .map(|(i, row)| (row.id.clone(), i))
            .collect();
        let ids: BTreeSet<_> = old.keys().chain(new.keys()).cloned().collect();
        let rows = ids
            .into_iter()
            .map(|id| {
                let before = old.get(&id).copied();
                let after = new.get(&id).copied();
                let mut delta = RowDifference {
                    id,
                    before,
                    after,
                    definition_changed: false,
                    value_changed: false,
                    status_changed: false,
                    timestamps_changed: false,
                };
                if let (Some(a), Some(b)) = (before, after) {
                    let a = &baseline.rows[a];
                    let b = &current.rows[b];
                    delta.definition_changed = a.name != b.name
                        || a.target != b.target
                        || a.unit != b.unit
                        || a.data_type != b.data_type
                        || a.enabled != b.enabled;
                    delta.value_changed = a.value != b.value || a.raw != b.raw;
                    delta.status_changed = a.status != b.status;
                    delta.timestamps_changed = a.received_unix_ms != b.received_unix_ms
                        || a.source_timestamp != b.source_timestamp
                        || a.server_timestamp != b.server_timestamp;
                }
                delta
            })
            .collect();
        Ok(Self {
            baseline,
            current,
            rows,
        })
    }
    /// # Errors
    /// Rejects output exceeding two capture budgets plus bounded difference metadata.
    pub fn json(&self) -> Result<Vec<u8>, String> {
        #[derive(Serialize)]
        struct Document<'a> {
            schema: &'static str,
            baseline: &'a ValueCapture,
            current: &'a ValueCapture,
            differences: &'a [RowDifference],
        }
        encode(
            &Document {
                schema: "rustman.value-comparison.v1",
                baseline: &self.baseline,
                current: &self.current,
                differences: &self.rows,
            },
            2 * MAX_CAPTURE_BYTES + 128 * 1024,
        )
    }
}
