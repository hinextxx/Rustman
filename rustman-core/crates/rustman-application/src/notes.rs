//! Bounded documentation, separate from protocol input and execution policy.
use crate::documents::StorageError;
mod collections;
pub use collections::{CollectionNotesRepository, SavedNotes};

pub const MAX_NOTE_BYTES: usize = 16 * 1024;

pub fn validate(text: &str) -> Result<(), StorageError> {
    if text.len() > MAX_NOTE_BYTES
        || text
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\t' | '\r' | '\n'))
    {
        return Err(StorageError::InvalidInput(
            "Notes must be at most 16 KiB and contain no control characters except tabs/newlines"
                .into(),
        ));
    }
    Ok(())
}
