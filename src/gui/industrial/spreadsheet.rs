//! Bounded definition-only spreadsheet admission shared by all point editors.
pub(super) fn decode<T>(
    text: &str,
    delimiter: u8,
    required: &[&str],
    optional: &[&str],
    max_rows: usize,
    mut map: impl FnMut(usize, &csv::StringRecord, &csv::StringRecord) -> Result<T, String>,
) -> Result<Vec<T>, String> {
    if text.len() > 2 * 1024 * 1024 {
        return Err("Paste exceeds 2 MiB".into());
    }
    if !matches!(delimiter, b',' | b'\t') {
        return Err("Choose CSV or spreadsheet TSV".into());
    }
    let mut reader = csv::ReaderBuilder::new().delimiter(delimiter).from_reader(text.as_bytes());
    let headers = reader.headers().map_err(|e| format!("Header: {e}"))?.clone();
    let mut unique = std::collections::HashSet::new();
    for header in &headers {
        if !required.contains(&header) && !optional.contains(&header) {
            return Err(format!("Unsupported column '{header}'; only definition columns are accepted (no runtime values or credentials)"));
        }
        if !unique.insert(header) {
            return Err(format!("Duplicate column '{header}'"));
        }
    }
    for name in required {
        if !unique.contains(name) {
            return Err(format!("Missing required column '{name}'"));
        }
    }
    let mut rows = Vec::new();
    for (index, record) in reader.records().enumerate() {
        if index >= max_rows {
            return Err(format!("Paste exceeds {max_rows} rows"));
        }
        let row = index + 2;
        let record = record.map_err(|e| format!("Row {row}: {e}"))?;
        rows.push(map(row, &headers, &record)?);
    }
    if rows.is_empty() {
        return Err("Paste contains no definitions".into());
    }
    Ok(rows)
}
