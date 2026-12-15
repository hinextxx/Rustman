//! Bounded inspection of already-retained traffic; never starts protocol work.
use rustman_application::sockets::{SocketEncoding, SocketEncodingExt};
use serde::Serialize;
#[path = "traffic/frozen.rs"]
pub(crate) mod frozen;

pub(crate) const MAX_QUERY_BYTES: usize = 256;
const MAX_EXPORT_BYTES: usize = 16 * 1024 * 1024;

pub(crate) struct TrafficQuery {
    text: String,
    hex: Option<Vec<u8>>,
    destination: String,
    direction: String,
}

impl TrafficQuery {
    pub(crate) fn new(text: &str, destination: &str, direction: &str) -> Result<Self, String> {
        if text.len() > MAX_QUERY_BYTES || destination.len() > MAX_QUERY_BYTES {
            return Err("Search fields are limited to 256 bytes".into());
        }
        let hex = text
            .strip_prefix("hex:")
            .map(|input| {
                SocketEncoding::Hex
                    .decode(input)
                    .map_err(|error| error.user_message())
            })
            .transpose()?;
        if hex.as_ref().is_some_and(Vec::is_empty) {
            return Err("Enter bytes after hex:".into());
        }
        Ok(Self {
            text: text.into(),
            hex,
            destination: destination.into(),
            direction: direction.into(),
        })
    }
    pub(crate) fn matches(&self, row: &TrafficRow<'_>) -> bool {
        (self.direction == "All" || self.direction == row.direction())
            && row
                .destination
                .unwrap_or_default()
                .contains(&self.destination)
            && match &self.hex {
                Some(needle) => row.bytes.is_some_and(|bytes| {
                    bytes.windows(needle.len()).any(|window| window == needle)
                }),
                None => {
                    row.message.contains(&self.text)
                        || row.bytes.is_some_and(|bytes| {
                            self.text.is_empty()
                                || bytes
                                    .windows(self.text.len())
                                    .any(|window| window == self.text.as_bytes())
                        })
                }
            }
    }
}

pub(crate) struct TrafficRow<'a> {
    pub mqtt_metadata: Option<rustman_application::protocol::MqttMessageMetadata>,
    pub time: &'a str,
    pub source: &'a str,
    pub destination: Option<&'a str>,
    pub message: &'a str,
    pub bytes: Option<&'a [u8]>,
    pub semantics: &'static str,
}

impl TrafficRow<'_> {
    fn direction(&self) -> &'static str {
        match self.source {
            "Client" | "TX" => "Sent",
            "Server" | "Broker" | "RX" | "Subscription" => "Received",
            _ => "System",
        }
    }
}

#[derive(Serialize)]
struct ExportRow<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    mqtt_metadata: Option<rustman_application::protocol::MqttMessageMetadata>,
    time: &'a str,
    source: &'a str,
    direction: &'static str,
    event_or_topic: Option<&'a str>,
    semantics: &'static str,
    display_text: &'a str,
    raw_hex: Option<String>,
}

pub(crate) fn export_snapshot<'a>(
    protocol: &str,
    rows: impl IntoIterator<Item = TrafficRow<'a>>,
) -> Result<Vec<u8>, String> {
    export_snapshot_at(protocol, &chrono::Utc::now().to_rfc3339(), None, rows)
}

pub(crate) fn export_snapshot_at<'a>(
    protocol: &str,
    captured_at: &str,
    skipped_at_capture: Option<usize>,
    rows: impl IntoIterator<Item = TrafficRow<'a>>,
) -> Result<Vec<u8>, String> {
    let entries = rows
        .into_iter()
        .map(|row| ExportRow {
            mqtt_metadata: row.mqtt_metadata,
            time: row.time,
            source: row.source,
            direction: row.direction(),
            event_or_topic: row.destination,
            semantics: row.semantics,
            display_text: row.message,
            raw_hex: row.bytes.map(|bytes| SocketEncoding::Hex.display(bytes)),
        })
        .collect::<Vec<_>>();
    if entries.is_empty() {
        return Err("No retained traffic matches the current filters".into());
    }
    // Existing stores bound input retention; the output writer additionally caps
    // JSON escaping/hex expansion without allocating an unbounded serialized buffer.
    struct BoundedOutput(Vec<u8>);
    impl std::io::Write for BoundedOutput {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            if self.0.len().saturating_add(bytes.len()) > MAX_EXPORT_BYTES {
                return Err(std::io::Error::other(
                    "Traffic export exceeds 16 MiB; narrow the filters",
                ));
            }
            self.0.extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    #[derive(Serialize)]
    struct Snapshot<'a> {
        format: &'static str,
        protocol: &'a str,
        captured_at: &'a str,
        #[serde(skip_serializing_if = "Option::is_none")]
        skipped_at_capture: Option<usize>,
        scope: &'static str,
        entries: Vec<ExportRow<'a>>,
    }
    let mut output = BoundedOutput(Vec::new());
    serde_json::to_writer_pretty(&mut output, &Snapshot {
        format: "rustman-traffic-v1", protocol, captured_at, skipped_at_capture,
        scope: "Filtered retained entries only; raw_hex is authoritative where present. Display text may be lossy. No delivery or complete-history guarantee.", entries,
    }).map_err(|error| error.to_string())?;
    Ok(output.0)
}
