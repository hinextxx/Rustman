use super::RustmanAppView;
use gpui_kit::{div, App, IntoElement, ParentElement, SharedString, Styled};
use gpui_kit::component::ActiveTheme;
use crate::gui::views::app_view::{markdown_code_block, view_state::ViewResponse};

pub(in crate::gui::views::app_view) const PREVIEW_BYTES: usize = 32 * 1024;
const PREVIEW_LINES: usize = 400;

pub(in crate::gui::views::app_view) fn response_text_view_id(
    channel: &'static str,
    revision: u64,
) -> gpui_kit::ElementId {
    // TextView debounces updates to an existing ID and keeps its old parsed body.
    // A new response gets fresh, synchronously initialized component state.
    gpui_kit::ElementId::Name(format!("{channel}-{revision}").into())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(in crate::gui::views::app_view) enum ResponseBodyKind {
    #[default]
    Empty,
    Json,
    Html,
    Xml,
    Image,
    Binary,
    Text,
}

pub(in crate::gui::views::app_view) fn response_body_kind(
    response: &ViewResponse,
) -> ResponseBodyKind {
    if response.image.is_some() {
        return ResponseBodyKind::Image;
    }
    if response.raw_lines.is_empty() {
        return ResponseBodyKind::Empty;
    }

    let content_type = response
        .headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("content-type"))
        .map(|(_, value)| value.to_ascii_lowercase())
        .unwrap_or_default();
    if content_type.contains("json") {
        ResponseBodyKind::Json
    } else if content_type.contains("html") {
        ResponseBodyKind::Html
    } else if content_type.contains("xml") {
        ResponseBodyKind::Xml
    } else if response
        .raw_lines
        .iter()
        .map(|line| line.len() + 1)
        .sum::<usize>()
        <= PREVIEW_BYTES
        && serde_json::from_str::<serde_json::Value>(&response.raw_lines.join("\n")).is_ok()
    {
        ResponseBodyKind::Json
    } else {
        ResponseBodyKind::Text
    }
}

#[derive(Default)]
pub(in crate::gui::views::app_view) struct ResponsePresentation {
    pub(in crate::gui::views::app_view) primary: SharedString,
    pub(in crate::gui::views::app_view) raw: SharedString,
    pub(in crate::gui::views::app_view) limited: bool,
    pub(in crate::gui::views::app_view) kind: ResponseBodyKind,
}

pub(in crate::gui::views::app_view) fn bounded_text(text: &str) -> &str {
    let mut end = text.len().min(PREVIEW_BYTES);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let end = text[..end]
        .match_indices('\n')
        .nth(PREVIEW_LINES - 1)
        .map_or(end, |(offset, _)| offset);
    &text[..end]
}

impl ResponsePresentation {
    pub(in crate::gui::views::app_view) fn new(response: &ViewResponse) -> Self {
        // Never join or parse the full body on the render path. Source stays in
        // ViewResponse; the UI cache holds only a bounded, UTF-8-safe preview.
        let mut raw = String::new();
        let mut limited = false;
        for (index, line) in response.raw_lines.iter().enumerate() {
            let remaining = PREVIEW_BYTES.saturating_sub(raw.len() + usize::from(index > 0));
            if index >= PREVIEW_LINES || remaining == 0 {
                limited = true;
                break;
            }
            if index > 0 {
                raw.push('\n');
            }
            let mut end = line.len().min(remaining);
            while !line.is_char_boundary(end) {
                end -= 1;
            }
            raw.push_str(&line[..end]);
            if end < line.len() {
                limited = true;
                break;
            }
        }
        let kind = response_body_kind(response);
        let body = if kind == ResponseBodyKind::Json && !limited {
            rustman_application::json_inspection::JsonDocument::parse(&raw)
                .and_then(|document| document.inspect(""))
                .unwrap_or_else(|_| raw.clone())
        } else {
            raw.clone()
        };
        let preview = bounded_text(&body);
        limited |= preview.len() < body.len();
        let language = match kind {
            ResponseBodyKind::Json => "json",
            ResponseBodyKind::Xml => "xml",
            _ => "text",
        };
        Self {
            primary: if kind == ResponseBodyKind::Html {
                preview.to_string().into()
            } else {
                markdown_code_block(language, preview).into()
            },
            raw: markdown_code_block("text", &raw).into(),
            limited,
            kind,
        }
    }
}

impl RustmanAppView {
    pub(super) fn response_preview_notice(cx: &App) -> impl IntoElement {
        div().flex_shrink_0().px_3().py_1().text_xs().text_color(cx.theme().muted_foreground)
            .child("Bounded preview (32 KiB / 400 lines). Copy and Download use the full retained body.")
    }
}
