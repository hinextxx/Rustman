//! File codecs for client-only definitions. Application policy owns admission.
pub(crate) mod paste;
use std::path::Path;
use serde::{Deserialize, Serialize};
use rustman_iot_api::ProtocolId;
use rustman_iot_application::point_exchange::{ClientPointDefinition, ClientPointDocument,
    MAX_CLIENT_POINT_DOCUMENT_BYTES};
use super::definition_exchange::PointTableFormat;

const HEADERS: &[&str] = &["kind", "version", "protocol", "list_name", "interval_ms", "name", "enabled",
    "target", "count", "data_type", "unit", "address_base", "byte_swap", "word_order", "scale", "offset"];

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CsvPoint {
    kind: String, version: u32, protocol: ProtocolId, list_name: String, interval_ms: u64,
    name: String, enabled: bool, target: String, count: u32, data_type: String, unit: u8,
    address_base: u8, byte_swap: bool, word_order: String, scale: String, offset: String,
}

pub(crate) fn encode(format: PointTableFormat, doc: &ClientPointDocument) -> Result<Vec<u8>, String> {
    doc.validate()?;
    let bytes = match format {
        PointTableFormat::Json => serde_json::to_vec_pretty(doc).map_err(|e| e.to_string())?,
        PointTableFormat::Csv => {
            let mut writer = csv::Writer::from_writer(Vec::new());
            for p in &doc.points {
                writer.serialize(CsvPoint { kind: doc.kind.clone(), version: doc.version,
                    protocol: doc.protocol.clone(), list_name: doc.name.clone(), interval_ms: doc.interval_ms,
                    name: p.name.clone(), enabled: p.enabled, target: p.target.clone(), count: p.count,
                    data_type: p.data_type.clone(), unit: p.unit, address_base: p.address_base,
                    byte_swap: p.byte_swap, word_order: p.word_order.clone(), scale: p.scale.clone(), offset: p.offset.clone(),
                }).map_err(|e| e.to_string())?;
            }
            writer.into_inner().map_err(|e| e.to_string())?
        }
    };
    check_size(&bytes)?;
    Ok(bytes)
}

fn check_size(bytes: &[u8]) -> Result<(), String> {
    if bytes.len() > MAX_CLIENT_POINT_DOCUMENT_BYTES { Err("Client point document exceeds 2 MiB".into()) }
    else { Ok(()) }
}

pub(crate) fn decode(path: &Path, bytes: &[u8]) -> Result<ClientPointDocument, String> {
    check_size(bytes)?;
    let doc: ClientPointDocument = match path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).as_deref() {
        Some("json") => serde_json::from_slice(bytes).map_err(|e| format!("Invalid client point JSON: {e}"))?,
        Some("csv") => {
            let mut reader = csv::Reader::from_reader(bytes);
            let headers = reader.headers().map_err(|e| e.to_string())?.clone();
            let unique: std::collections::HashSet<_> = headers.iter().collect();
            if headers.len() != HEADERS.len() || unique.len() != HEADERS.len() || !HEADERS.iter().all(|h| unique.contains(h)) {
                return Err(format!("Expected client point CSV headers: {}", HEADERS.join(",")));
            }
            let mut doc: Option<ClientPointDocument> = None;
            for (index, row) in reader.deserialize::<CsvPoint>().enumerate() {
                if index >= rustman_iot_application::MAX_POINTS { return Err("Client point CSV exceeds 128 rows".into()); }
                let row = row.map_err(|e| format!("CSV row {}: {e}", index + 2))?;
                let doc = doc.get_or_insert_with(|| ClientPointDocument { kind: row.kind.clone(), version: row.version,
                    protocol: row.protocol.clone(), name: row.list_name.clone(), interval_ms: row.interval_ms, points: Vec::new() });
                if doc.kind != row.kind || doc.version != row.version || doc.protocol != row.protocol
                    || doc.name != row.list_name || doc.interval_ms != row.interval_ms {
                    return Err(format!("CSV row {} has inconsistent list metadata", index + 2));
                }
                doc.points.push(ClientPointDefinition { name: row.name, enabled: row.enabled, target: row.target,
                    count: row.count, data_type: row.data_type, unit: row.unit, address_base: row.address_base,
                    byte_swap: row.byte_swap, word_order: row.word_order, scale: row.scale, offset: row.offset });
            }
            doc.ok_or("Client point CSV contains no definitions")?
        }
        _ => return Err("Client point lists must use .csv or .json".into()),
    };
    doc.validate()?;
    Ok(doc)
}
