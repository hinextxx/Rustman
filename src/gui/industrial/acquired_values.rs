use std::io::{self, Write};

use rustman_iot_application::acquisition::{MAX_CAPTURE_BYTES, ValueCapture};

use super::definition_exchange::PointTableFormat;

pub(crate) fn export(path: &std::path::Path, format: PointTableFormat, capture: &ValueCapture) -> Result<(), String> {
    let bytes = encode(format, capture)?;
    rustman_infrastructure::export::write_export_file_sync(path, &bytes)
}

#[derive(Default)]
struct BoundedOutput(Vec<u8>);

impl Write for BoundedOutput {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() > MAX_CAPTURE_BYTES.saturating_sub(self.0.len()) {
            return Err(io::Error::other(
                "Serialized values exceed the 8 MiB export limit",
            ));
        }
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

// CSV quoting alone does not prevent spreadsheet formula interpretation.
fn csv_text(value: String) -> String {
    if value.trim_start().starts_with(['=', '+', '-', '@']) || value.starts_with(['\t', '\r', '\n'])
    {
        format!("'{value}")
    } else {
        value
    }
}

pub(crate) fn encode(format: PointTableFormat, capture: &ValueCapture) -> Result<Vec<u8>, String> {
    let mut output = BoundedOutput::default();
    if format == PointTableFormat::Json {
        serde_json::to_writer_pretty(&mut output, capture).map_err(|e| e.to_string())?;
    } else {
        let mut writer = csv::Writer::from_writer(&mut output);
        writer
            .write_record([
                "schema",
                "captured_unix_ms",
                "protocol",
                "source",
                "source_id",
                "scope",
                "total_count",
                "filtered_count",
                "selected_count",
                "hidden_selected_count",
                "id",
                "name",
                "target",
                "unit",
                "data_type",
                "enabled",
                "status",
                "value_json",
                "raw_json",
                "received_unix_ms",
                "source_timestamp",
                "server_timestamp",
            ])
            .map_err(|e| e.to_string())?;
        let scope = serde_json::to_value(capture.scope).map_err(|e| e.to_string())?;
        for row in &capture.rows {
            let record = vec![
                capture.schema.into(),
                capture.captured_unix_ms.clone(),
                capture.protocol.clone(),
                capture.source.clone(),
                capture.source_id.clone(),
                scope.as_str().unwrap_or_default().into(),
                capture.total_count.to_string(),
                capture.filtered_count.to_string(),
                capture.selected_count.to_string(),
                capture.hidden_selected_count.to_string(),
                row.id.clone(),
                row.name.clone(),
                row.target.clone(),
                row.unit.map_or(String::new(), |v| v.to_string()),
                row.data_type.clone(),
                row.enabled.to_string(),
                row.status.clone(),
                row.value
                    .as_ref()
                    .map(serde_json::to_string)
                    .transpose()
                    .map_err(|e| e.to_string())?
                    .unwrap_or_default(),
                row.raw
                    .as_ref()
                    .map(serde_json::to_string)
                    .transpose()
                    .map_err(|e| e.to_string())?
                    .unwrap_or_default(),
                row.received_unix_ms.clone().unwrap_or_default(),
                row.source_timestamp.clone().unwrap_or_default(),
                row.server_timestamp.clone().unwrap_or_default(),
            ];
            writer
                .write_record(record.into_iter().map(csv_text))
                .map_err(|e| e.to_string())?;
        }
        writer.flush().map_err(|e| e.to_string())?;
    }
    Ok(output.0)
}
