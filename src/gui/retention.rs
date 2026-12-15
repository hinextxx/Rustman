//! Presentation retention only. Never apply these limits to transmitted data or scripts.
use std::collections::VecDeque;

pub(crate) const LOG_BYTES: usize = 2 * 1024 * 1024;
pub(crate) const LOG_ROWS: usize = 1_000;
pub(crate) const LOG_FIELD_BYTES: usize = 64 * 1024;
pub(crate) const RESPONSE_BYTES: usize = 20 * 1024 * 1024;
pub(crate) const RESPONSE_CACHE_BYTES: usize = 64 * 1024 * 1024;
pub(crate) const LOG_RETENTION_HINT: &str =
    "Recent traffic only: 2 MiB per log; long fields show a labeled preview. Copy/export uses retained data.";

pub(crate) fn clip_text(mut text: String) -> String {
    if text.len() <= LOG_FIELD_BYTES { return text; }
    let original = text.len();
    let mut end = LOG_FIELD_BYTES - 128;
    while !text.is_char_boundary(end) { end -= 1; }
    text.truncate(end);
    text.push_str(&format!("\n[Display truncated: {end} of {original} bytes retained]"));
    text.shrink_to_fit();
    text
}

pub(crate) fn trim_oldest<T>(
    rows: &mut VecDeque<T>, max_rows: usize, max_bytes: usize, size: impl Fn(&T) -> usize,
) -> usize {
    let mut bytes = rows.iter().map(&size).fold(0usize, usize::saturating_add);
    let mut removed = 0;
    while rows.len() > max_rows || bytes > max_bytes {
        let Some(row) = rows.pop_front() else { break };
        bytes = bytes.saturating_sub(size(&row));
        removed += 1;
    }
    removed
}
