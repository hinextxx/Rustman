use std::collections::VecDeque;
use crate::gui::{retention, views::app_view::state::IndustrialLogEntry};

pub(in crate::gui::views::app_view) fn push(rows: &mut VecDeque<IndustrialLogEntry>, mut entry: IndustrialLogEntry) {
    entry.time = retention::clip_text(entry.time);
    entry.source = retention::clip_text(entry.source);
    entry.message = retention::clip_text(entry.message);
    entry.detail = entry.detail.map(retention::clip_text);
    rows.push_back(entry);
    retention::trim_oldest(rows, retention::LOG_ROWS, retention::LOG_BYTES, |row| {
        row.time.len() + row.source.len() + row.message.len() + row.detail.as_ref().map_or(0, String::len)
    });
}
