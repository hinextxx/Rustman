//! Environment-specific columns and atomic draft application; no storage effects.
use super::editor::EnvironmentDraft;
use crate::domain::{catalog::EnvironmentEntry, EnvironmentEntryId};

pub fn parse(text: &str, delimiter: u8) -> Result<Vec<EnvironmentEntry>, String> {
    let table = crate::table_exchange::parse(
        text,
        delimiter,
        &["key", "value", "enabled"],
        &["key", "value"],
    )?;
    table
        .rows
        .iter()
        .map(|row| {
            Ok(EnvironmentEntry {
                id: EnvironmentEntryId::new(),
                key: table.cell(row, "key").unwrap_or_default().to_owned(),
                value: table.cell(row, "value").unwrap_or_default().to_owned(),
                enabled: table.enabled(row)?,
            })
        })
        .collect()
}

pub fn encode(rows: &[EnvironmentEntry], delimiter: u8) -> Result<String, String> {
    crate::table_exchange::encode(
        &["key", "value", "enabled"],
        rows.iter().map(|row| {
            vec![
                row.key.as_str(),
                row.value.as_str(),
                if row.enabled { "true" } else { "false" },
            ]
        }),
        delimiter,
    )
}

pub fn apply(
    draft: &mut EnvironmentDraft,
    incoming: &[EnvironmentEntry],
    append: bool,
) -> Result<(), String> {
    let mut next = draft.clone();
    let mut rows = if append {
        draft.environment().entries.clone()
    } else {
        Vec::new()
    };
    rows.extend_from_slice(incoming);
    next.replace(rows)?;
    next.validate()?;
    *draft = next;
    Ok(())
}
