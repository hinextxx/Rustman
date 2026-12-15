//! Bounded delimited tables; upstream csv owns quoting, records and line endings.
use std::collections::HashMap;

pub const MAX_TABLE_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_TABLE_ROWS: usize = 1024;

pub struct ParsedTable {
    columns: HashMap<String, usize>,
    pub rows: Vec<csv::StringRecord>,
}

impl ParsedTable {
    pub fn cell<'a>(&self, row: &'a csv::StringRecord, name: &str) -> Option<&'a str> {
        self.columns.get(name).and_then(|index| row.get(*index))
    }

    pub fn enabled(&self, row: &csv::StringRecord) -> Result<bool, String> {
        match self.cell(row, "enabled") {
            None | Some("true" | "1") => Ok(true),
            Some("false" | "0") => Ok(false),
            _ => Err(format!(
                "Row {}, column {}: enabled must be true, false, 1 or 0",
                row.position().map_or(2, csv::Position::line),
                self.columns["enabled"] + 1
            )),
        }
    }
}

pub fn parse(
    text: &str,
    delimiter: u8,
    allowed: &[&str],
    required: &[&str],
) -> Result<ParsedTable, String> {
    validate_delimiter(delimiter)?;
    if text.len() > MAX_TABLE_BYTES {
        return Err("Table exceeds 2 MiB".into());
    }
    let mut reader = csv::ReaderBuilder::new()
        .delimiter(delimiter)
        .trim(csv::Trim::None)
        .from_reader(text.trim_start_matches('\u{feff}').as_bytes());
    let headers = reader.headers().map_err(csv_error)?.clone();
    let mut columns = HashMap::new();
    for (index, header) in headers.iter().enumerate() {
        if !allowed.contains(&header) {
            return Err(format!(
                "Row 1, column {}: expected {}",
                index + 1,
                allowed.join(", ")
            ));
        }
        if columns.insert(header.to_owned(), index).is_some() {
            return Err(format!(
                "Row 1, column {}: duplicate column {header}",
                index + 1
            ));
        }
    }
    for name in required {
        if !columns.contains_key(*name) {
            return Err(format!("Row 1: {name} column is required"));
        }
    }
    let mut rows = Vec::new();
    for row in reader.records() {
        if rows.len() == MAX_TABLE_ROWS {
            return Err(format!("Table exceeds {MAX_TABLE_ROWS} rows"));
        }
        rows.push(row.map_err(csv_error)?);
    }
    if rows.is_empty() {
        return Err("The table contains no data rows".into());
    }
    Ok(ParsedTable { columns, rows })
}

pub fn encode<'a>(
    headers: &[&str],
    rows: impl IntoIterator<Item = Vec<&'a str>>,
    delimiter: u8,
) -> Result<String, String> {
    validate_delimiter(delimiter)?;
    let mut writer = csv::WriterBuilder::new()
        .delimiter(delimiter)
        .from_writer(Vec::new());
    writer.write_record(headers).map_err(csv_error)?;
    for (index, row) in rows.into_iter().enumerate() {
        if index == MAX_TABLE_ROWS {
            return Err(format!("Table exceeds {MAX_TABLE_ROWS} rows"));
        }
        writer.write_record(row).map_err(csv_error)?;
        if writer.get_ref().len() > MAX_TABLE_BYTES {
            return Err("Table exceeds 2 MiB".into());
        }
    }
    let bytes = writer
        .into_inner()
        .map_err(|_| "Could not encode table".to_string())?;
    if bytes.len() > MAX_TABLE_BYTES {
        return Err("Table exceeds 2 MiB".into());
    }
    String::from_utf8(bytes).map_err(|_| "Could not encode table as UTF-8".into())
}

fn validate_delimiter(delimiter: u8) -> Result<(), String> {
    if [b',', b'\t'].contains(&delimiter) {
        Ok(())
    } else {
        Err("Choose CSV or spreadsheet TSV".into())
    }
}

fn csv_error(error: csv::Error) -> String {
    let line = error.position().map_or(1, csv::Position::line);
    match error.kind() {
        csv::ErrorKind::UnequalLengths {
            expected_len, len, ..
        } => format!("Row {line}: expected {expected_len} columns, found {len}"),
        _ => format!("Row {line}: invalid delimited table"),
    }
}
