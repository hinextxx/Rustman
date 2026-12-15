//! Bounded parsing for transactional request row editors.
use rustman_domain::request::InputRow;

pub const MAX_INPUT_ROWS: usize = 512;
pub const MAX_INPUT_ROWS_BYTES: usize = 1024 * 1024;

pub fn parse_input_rows(value: &str) -> Result<Vec<InputRow>, String> {
    if value.len() > MAX_INPUT_ROWS_BYTES {
        return Err("Entries exceed the 1 MiB input limit".into());
    }
    let rows: Vec<InputRow> = serde_json::from_str(value).map_err(|_| {
        "Use a JSON array of objects with string key/value and boolean enabled fields".to_string()
    })?;
    if rows.len() > MAX_INPUT_ROWS {
        return Err("An editor can contain at most 512 rows".into());
    }
    Ok(rows)
}
