//! Environment drafts never mutate storage until an explicit optimistic Save.
use crate::{
    catalog::Versioned,
    domain::catalog::{Environment, EnvironmentEntry, MAX_ENVIRONMENT_ENTRIES},
    domain::EnvironmentEntryId,
    records::RecordRevision,
};

pub const MAX_ENVIRONMENT_DRAFT_BYTES: usize = 2 * 1024 * 1024;

#[derive(Clone, Debug)]
pub struct EnvironmentDraft {
    revision: RecordRevision,
    saved: Environment,
    draft: Environment,
}

impl EnvironmentDraft {
    pub fn new(saved: Versioned<Environment>) -> Self {
        Self {
            revision: saved.revision,
            draft: saved.value.clone(),
            saved: saved.value,
        }
    }

    pub fn environment(&self) -> &Environment {
        &self.draft
    }
    pub fn expected_revision(&self) -> RecordRevision {
        self.revision
    }
    pub fn is_dirty(&self) -> bool {
        self.draft != self.saved
    }
    pub fn discard(&mut self) {
        self.draft = self.saved.clone();
    }

    pub fn edit(
        &mut self,
        id: EnvironmentEntryId,
        key: Option<String>,
        value: Option<String>,
        enabled: Option<bool>,
    ) -> Result<(), String> {
        let mut next = self.draft.entries.clone();
        let row = next
            .iter_mut()
            .find(|row| row.id == id)
            .ok_or("Environment row no longer exists")?;
        if let Some(key) = key {
            row.key = key;
        }
        if let Some(value) = value {
            row.value = value;
        }
        if let Some(enabled) = enabled {
            row.enabled = enabled;
        }
        self.replace(next)
    }

    pub fn add(&mut self) -> Result<EnvironmentEntryId, String> {
        let id = EnvironmentEntryId::new();
        let mut rows = self.draft.entries.clone();
        let mut number = 1;
        let key = loop {
            let key = format!("new_key_{number}");
            if !rows.iter().any(|row| row.key.trim() == key) {
                break key;
            }
            number += 1;
        };
        rows.push(EnvironmentEntry {
            id,
            key,
            value: String::new(),
            enabled: true,
        });
        self.replace(rows)?;
        Ok(id)
    }

    pub fn remove(&mut self, id: EnvironmentEntryId) -> Result<(), String> {
        let before = self.draft.entries.len();
        self.draft.entries.retain(|row| row.id != id);
        if self.draft.entries.len() == before {
            return Err("Environment row no longer exists".into());
        }
        Ok(())
    }

    pub fn move_row(&mut self, id: EnvironmentEntryId, offset: isize) -> Result<(), String> {
        let rows = &mut self.draft.entries;
        let index = rows
            .iter()
            .position(|row| row.id == id)
            .ok_or("Environment row no longer exists")?;
        let target = index
            .checked_add_signed(offset)
            .filter(|target| *target < rows.len())
            .ok_or("Already at the table boundary")?;
        let row = rows.remove(index);
        rows.insert(target, row);
        Ok(())
    }

    /// Size admission allows an unfinished key; full document validation belongs to Save.
    pub fn replace(&mut self, rows: Vec<EnvironmentEntry>) -> Result<(), String> {
        if rows.len() > MAX_ENVIRONMENT_ENTRIES {
            return Err(format!(
                "Environment exceeds {MAX_ENVIRONMENT_ENTRIES} rows"
            ));
        }
        let mut next = self.draft.clone();
        next.entries = rows;
        if serde_json::to_vec(&next)
            .map_err(|_| "Could not measure environment")?
            .len()
            > MAX_ENVIRONMENT_DRAFT_BYTES
        {
            return Err("Environment draft exceeds 2 MiB".into());
        }
        self.draft = next;
        Ok(())
    }

    pub fn validate(&self) -> Result<(), String> {
        if serde_json::to_vec(&self.draft)
            .map_err(|_| "Could not measure environment")?
            .len() > MAX_ENVIRONMENT_DRAFT_BYTES
        {
            return Err("Environment draft exceeds 2 MiB".into());
        }
        let mut keys = std::collections::HashSet::new();
        for (index, row) in self.draft.entries.iter().enumerate() {
            crate::domain::catalog::validate_name(&row.key)
                .map_err(|error| format!("Row {}: {error}", index + 1))?;
            if !keys.insert(row.key.trim()) {
                return Err(format!(
                    "Row {}: duplicate variable name {}",
                    index + 1,
                    row.key.trim()
                ));
            }
        }
        self.draft.validate().map_err(str::to_owned)
    }
}
