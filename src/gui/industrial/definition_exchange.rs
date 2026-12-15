pub(crate) mod paste;

use std::{fs::File, io::Read, path::Path};

use rustman_iot_api::simulation::MAX_SIMULATION_POINTS;
use serde::{
    de::{DeserializeSeed, Error, SeqAccess, Visitor},
    Deserialize, Deserializer, Serialize,
};

use crate::gui::session::IndustrialSimulatorPointDraft;

const DOCUMENT_VERSION: u32 = 1;
const MAX_POINT_TABLE_BYTES: usize = 2 * 1024 * 1024;

pub(crate) fn preview_text(value: &str) -> String {
    let mut text: String = value.chars().take(80).collect();
    if value.chars().nth(80).is_some() { text.push_str("..."); }
    text
}

/// Warn about exact device/target duplicates, not protocol-specific address overlap.
pub(crate) fn duplicate_target_warning(
    existing: &[IndustrialSimulatorPointDraft],
    imported: &[IndustrialSimulatorPointDraft],
) -> String {
    let mut seen: std::collections::HashSet<_> = existing.iter()
        .map(|point| (point.device_id.trim(), point.target.trim())).collect();
    let mut warning = String::new();
    let mut duplicates = 0;
    for (index, point) in imported.iter().enumerate() {
        if !seen.insert((point.device_id.trim(), point.target.trim())) {
            if duplicates < 4 {
                warning.push_str(&format!("\n- Row {}: {} / {}", index + 1,
                    preview_text(&point.device_id), preview_text(&point.target)));
            }
            duplicates += 1;
        }
    }
    if duplicates == 0 { return String::new(); }
    if duplicates > 4 { warning.push_str(&format!("\n... and {} more", duplicates - 4)); }
    format!("\n\nDuplicate device/target warnings:{warning}\nReview these definitions before starting. Address overlap is not checked.")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PointTableFormat {
    Csv,
    Json,
}

impl PointTableFormat {
    pub(crate) fn extension(self) -> &'static str {
        match self {
            Self::Csv => "csv",
            Self::Json => "json",
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Csv => "CSV",
            Self::Json => "JSON",
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct PointTableDocument {
    version: u32,
    protocol: String,
    #[serde(deserialize_with = "deserialize_points")]
    points: Vec<IndustrialSimulatorPointDraft>,
}

fn point_limit_error() -> String {
    format!("The point table cannot contain more than {MAX_SIMULATION_POINTS} points")
}

fn input_size_error() -> String {
    format!("Point table input exceeds the {MAX_POINT_TABLE_BYTES}-byte size limit")
}

fn deserialize_points<'de, D>(
    deserializer: D,
) -> Result<Vec<IndustrialSimulatorPointDraft>, D::Error>
where
    D: Deserializer<'de>,
{
    struct PointsVisitor;

    impl<'de> Visitor<'de> for PointsVisitor {
        type Value = Vec<IndustrialSimulatorPointDraft>;

        fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(
                formatter,
                "an array of at most {MAX_SIMULATION_POINTS} points"
            )
        }

        fn visit_seq<A>(self, mut sequence: A) -> Result<Self::Value, A::Error>
        where
            A: SeqAccess<'de>,
        {
            let mut points = Vec::new();
            while points.len() < MAX_SIMULATION_POINTS {
                match sequence.next_element().map_err(|error| {
                    A::Error::custom(format!("Invalid point {}: {error}", points.len() + 1))
                })? {
                    Some(point) => points.push(point),
                    None => return Ok(points),
                }
            }
            // Detect an extra element without deserializing or allocating its contents.
            sequence.next_element_seed(RejectExtraPoint)?;
            Ok(points)
        }
    }

    struct RejectExtraPoint;

    impl<'de> DeserializeSeed<'de> for RejectExtraPoint {
        type Value = ();

        fn deserialize<D>(self, _deserializer: D) -> Result<Self::Value, D::Error>
        where
            D: Deserializer<'de>,
        {
            Err(D::Error::custom(point_limit_error()))
        }
    }

    deserializer.deserialize_seq(PointsVisitor)
}

pub(crate) fn read_bounded(path: &Path) -> Result<Vec<u8>, String> {
    // Reject known special files before opening, then recheck the opened handle.
    let metadata = std::fs::metadata(path)
        .map_err(|error| format!("Could not inspect point table file: {error}"))?;
    if !metadata.is_file() {
        return Err("Point table input must be a regular file".into());
    }
    let file =
        File::open(path).map_err(|error| format!("Could not open point table file: {error}"))?;
    let metadata = file
        .metadata()
        .map_err(|error| format!("Could not inspect point table file: {error}"))?;
    if !metadata.is_file() {
        return Err("Point table input must be a regular file".into());
    }
    if metadata.len() > MAX_POINT_TABLE_BYTES as u64 {
        return Err(input_size_error());
    }

    let mut content = Vec::new();
    file.take((MAX_POINT_TABLE_BYTES + 1) as u64)
        .read_to_end(&mut content)
        .map_err(|error| format!("Could not read point table file: {error}"))?;
    // The file may have grown since its metadata was read.
    if content.len() > MAX_POINT_TABLE_BYTES {
        return Err(input_size_error());
    }
    Ok(content)
}

#[derive(Debug, Serialize, Deserialize)]
struct CsvPoint {
    #[serde(alias = "schema_version")]
    version: u32,
    #[serde(alias = "protocol_id")]
    protocol: String,
    #[serde(alias = "point_id")]
    id: String,
    #[serde(alias = "device")]
    device_id: String,
    name: String,
    #[serde(alias = "address")]
    target: String,
    #[serde(alias = "type")]
    data_type: String,
    #[serde(alias = "initial_value")]
    value: String,
    #[serde(alias = "writeable")]
    writable: bool,
    #[serde(alias = "active")]
    enabled: bool,
    #[serde(alias = "simulation_rule")]
    simulation: String,
}

pub(crate) fn encode(
    format: PointTableFormat,
    protocol: &str,
    points: &[IndustrialSimulatorPointDraft],
) -> Result<Vec<u8>, String> {
    if points.is_empty() {
        return Err("The point table is empty".into());
    }
    if points.len() > MAX_SIMULATION_POINTS {
        return Err(point_limit_error());
    }

    match format {
        PointTableFormat::Json => serde_json::to_vec_pretty(&PointTableDocument {
            version: DOCUMENT_VERSION,
            protocol: protocol.to_string(),
            points: points.to_vec(),
        })
        .map_err(|error| format!("Could not encode point table JSON: {error}")),
        PointTableFormat::Csv => {
            let mut writer = csv::Writer::from_writer(Vec::new());
            for point in points {
                writer
                    .serialize(CsvPoint {
                        version: DOCUMENT_VERSION,
                        protocol: protocol.to_string(),
                        id: point.id.clone(),
                        device_id: point.device_id.clone(),
                        name: point.name.clone(),
                        target: point.target.clone(),
                        data_type: point.data_type.clone(),
                        value: point.value.clone(),
                        writable: point.writable,
                        enabled: point.enabled,
                        simulation: serde_json::to_string(&point.simulation).map_err(|error| {
                            format!("Could not encode simulation rule: {error}")
                        })?,
                    })
                    .map_err(|error| format!("Could not encode point table CSV: {error}"))?;
            }
            writer
                .into_inner()
                .map_err(|error| format!("Could not finalize point table CSV: {error}"))
        }
    }
}

pub(crate) fn decode(
    path: &Path,
    content: &[u8],
) -> Result<(String, Vec<IndustrialSimulatorPointDraft>), String> {
    if content.len() > MAX_POINT_TABLE_BYTES {
        return Err(input_size_error());
    }
    let format = match path.extension().and_then(|extension| extension.to_str()) {
        Some(extension) if extension.eq_ignore_ascii_case("json") => PointTableFormat::Json,
        Some(extension) if extension.eq_ignore_ascii_case("csv") => PointTableFormat::Csv,
        _ => return Err("Point table files must use .csv or .json".into()),
    };

    let (protocol, points) = match format {
        PointTableFormat::Json => {
            let document = serde_json::from_slice::<PointTableDocument>(content)
                .map_err(|error| format!("Invalid point table JSON: {error}"))?;
            if document.version != DOCUMENT_VERSION {
                return Err(format!(
                    "Unsupported point table version: {}",
                    document.version
                ));
            }
            (document.protocol, document.points)
        }
        PointTableFormat::Csv => {
            let mut reader = csv::Reader::from_reader(content);
            let headers = reader
                .headers()
                .map_err(|error| format!("Invalid point table CSV row 1: {error}"))?
                .clone();
            let mut protocol = None;
            let mut points = Vec::new();
            for (index, record) in reader.records().enumerate() {
                let row_number = index + 2;
                let row_error =
                    |error| format!("Invalid point table CSV row {row_number}: {error}");
                if points.len() == MAX_SIMULATION_POINTS {
                    return Err(row_error(point_limit_error()));
                }
                let record = record.map_err(|error| row_error(error.to_string()))?;
                let row: CsvPoint = record
                    .deserialize(Some(&headers))
                    .map_err(|error| row_error(error.to_string()))?;
                if row.version != DOCUMENT_VERSION {
                    return Err(row_error(format!(
                        "Unsupported point table version: {}",
                        row.version
                    )));
                }
                if let Some(expected) = protocol.as_deref() {
                    if expected != row.protocol {
                        return Err(row_error(
                            "Point table CSV contains multiple protocols".into(),
                        ));
                    }
                } else {
                    protocol = Some(row.protocol.clone());
                }
                let simulation = serde_json::from_str(&row.simulation).map_err(|error| {
                    row_error(format!("Invalid simulation rule for '{}': {error}", row.id))
                })?;
                points.push(IndustrialSimulatorPointDraft {
                    id: row.id,
                    device_id: row.device_id,
                    name: row.name,
                    target: row.target,
                    data_type: row.data_type,
                    value: row.value,
                    writable: row.writable,
                    enabled: row.enabled,
                    simulation,
                });
            }
            (protocol.unwrap_or_default(), points)
        }
    };

    if points.is_empty() {
        return Err("The point table is empty".into());
    }
    Ok((protocol, points))
}
