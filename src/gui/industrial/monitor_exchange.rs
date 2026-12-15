//! Bounded file codecs for portable monitoring definitions.
pub(crate) mod paste;
use super::definition_exchange::PointTableFormat;
use rustman_iot_application::monitor_exchange::{MonitorDocument, MonitorNode};
use serde::{Deserialize, Serialize};
use std::path::Path;
const LIMIT: usize = 2 * 1024 * 1024;
const HEADERS: &[&str] = &[
    "kind",
    "version",
    "name",
    "publishing_ms",
    "sampling_ms",
    "queue_size",
    "discard_oldest",
    "absolute_deadband",
    "node_id",
    "enabled",
];

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CsvNode {
    kind: String,
    version: u32,
    name: String,
    publishing_ms: u64,
    sampling_ms: u64,
    queue_size: u32,
    discard_oldest: bool,
    absolute_deadband: String,
    node_id: String,
    enabled: bool,
}
impl CsvNode {
    fn document(&self) -> MonitorDocument {
        MonitorDocument {
            kind: self.kind.clone(),
            version: self.version,
            name: self.name.clone(),
            publishing_ms: self.publishing_ms,
            sampling_ms: self.sampling_ms,
            queue_size: self.queue_size,
            discard_oldest: self.discard_oldest,
            absolute_deadband: self.absolute_deadband.clone(),
            nodes: vec![],
        }
    }
}

pub(crate) fn encode(format: PointTableFormat, doc: &MonitorDocument) -> Result<Vec<u8>, String> {
    doc.validate()?;
    let bytes = match format {
        PointTableFormat::Json => serde_json::to_vec_pretty(doc).map_err(|e| e.to_string())?,
        PointTableFormat::Csv => {
            let mut writer = csv::Writer::from_writer(Vec::new());
            for node in &doc.nodes {
                writer
                    .serialize(CsvNode {
                        kind: doc.kind.clone(),
                        version: doc.version,
                        name: doc.name.clone(),
                        publishing_ms: doc.publishing_ms,
                        sampling_ms: doc.sampling_ms,
                        queue_size: doc.queue_size,
                        discard_oldest: doc.discard_oldest,
                        absolute_deadband: doc.absolute_deadband.clone(),
                        node_id: node.node_id.clone(),
                        enabled: node.enabled,
                    })
                    .map_err(|e| e.to_string())?;
            }
            writer.into_inner().map_err(|e| e.to_string())?
        }
    };
    if bytes.len() > LIMIT {
        return Err("Monitoring document exceeds 2 MiB".into());
    }
    Ok(bytes)
}

pub(crate) fn decode(path: &Path, bytes: &[u8]) -> Result<MonitorDocument, String> {
    if bytes.len() > LIMIT {
        return Err("Monitoring document exceeds 2 MiB".into());
    }
    let doc: MonitorDocument = match path
        .extension()
        .and_then(|s| s.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("json") => {
            serde_json::from_slice(bytes).map_err(|e| format!("Invalid monitoring JSON: {e}"))?
        }
        Some("csv") => {
            let mut reader = csv::Reader::from_reader(bytes);
            let headers = reader.headers().map_err(|e| e.to_string())?;
            let unique: std::collections::BTreeSet<_> = headers.iter().collect();
            if headers.len() != HEADERS.len()
                || unique.len() != HEADERS.len()
                || !HEADERS.iter().all(|h| unique.contains(h))
            {
                return Err(format!(
                    "Expected monitoring CSV headers: {}",
                    HEADERS.join(",")
                ));
            }
            let mut document: Option<MonitorDocument> = None;
            let mut nodes = Vec::new();
            for (index, row) in reader.deserialize::<CsvNode>().enumerate() {
                if index >= rustman_iot_api::MAX_MONITOR_POINTS {
                    return Err("Monitoring CSV exceeds 64 nodes".into());
                }
                let row = row.map_err(|e| format!("CSV row {}: {e}", index + 2))?;
                let metadata = row.document();
                if document.as_ref().is_some_and(|d| d != &metadata) {
                    return Err(format!(
                        "CSV row {} has inconsistent group metadata",
                        index + 2
                    ));
                }
                document = Some(metadata);
                nodes.push(MonitorNode {
                    node_id: row.node_id,
                    enabled: row.enabled,
                });
            }
            let mut doc = document.ok_or("Monitoring CSV contains no nodes")?;
            doc.nodes = nodes;
            doc
        }
        _ => return Err("Monitoring groups must use .csv or .json".into()),
    };
    doc.validate()?;
    Ok(doc)
}
