//! Lossless ordered request rows over the shared upstream CSV boundary.
use super::AuthoredRow;
pub use crate::table_exchange::{MAX_TABLE_BYTES, MAX_TABLE_ROWS};

pub fn parse(text: &str, delimiter: u8) -> Result<Vec<AuthoredRow>, String> {
    let table = crate::table_exchange::parse(
        text,
        delimiter,
        &["key", "value", "enabled", "description"],
        &["key", "value"],
    )?;
    let mut rows = Vec::new();
    for record in &table.rows {
        let description = table
            .cell(record, "description")
            .unwrap_or_default()
            .to_owned();
        if description.len() > 64 * 1024 {
            return Err(format!(
                "Row {}: description exceeds 64 KiB",
                record.position().map_or(2, csv::Position::line)
            ));
        }
        rows.push(AuthoredRow {
            key: table.cell(record, "key").unwrap_or_default().to_owned(),
            value: table.cell(record, "value").unwrap_or_default().to_owned(),
            enabled: table.enabled(record)?,
            description,
        });
    }
    if rows.iter().map(|row| row.description.len()).sum::<usize>() > 1024 * 1024 {
        return Err("Descriptions exceed 1 MiB".into());
    }
    Ok(rows)
}

pub fn encode(rows: &[AuthoredRow], delimiter: u8) -> Result<String, String> {
    crate::table_exchange::encode(
        &["key", "value", "enabled", "description"],
        rows.iter().map(|row| {
            vec![
                row.key.as_str(),
                row.value.as_str(),
                if row.enabled { "true" } else { "false" },
                row.description.as_str(),
            ]
        }),
        delimiter,
    )
}
