//! An inspection session owns immutable rows; live acquisition is never paused.
use super::*;
use crate::gui::traffic::{TrafficQuery, frozen::FrozenTraffic};
use gpui_kit::component::{
    Disableable, WindowExt,
    input::{Input, InputEvent},
    text::TextView,
};
use logs::TrafficScope;
use std::sync::Arc;

struct Inspector {
    snapshot: Arc<FrozenTraffic>,
    query: Entity<InputState>,
    selected: usize,
}

impl RustmanAppView {
    pub(super) fn inspect_frozen_traffic(&mut self, scope: TrafficScope, cx: &mut Context<Self>) {
        let snapshot = match self.filtered_traffic_rows(scope, cx) {
            Ok(rows) => Arc::new(FrozenTraffic::capture(rows)),
            Err(error) => {
                self.set_local_error_message(error, cx);
                return;
            }
        };
        self.open_frozen_traffic_inspector(scope.id(), snapshot, cx);
    }

    pub(in crate::gui::views::app_view) fn open_frozen_traffic_inspector(
        &mut self,
        protocol: &'static str,
        snapshot: Arc<FrozenTraffic>,
        cx: &mut Context<Self>,
    ) {
        // Button listeners already borrow the window; create inputs after that borrow ends.
        let owner = cx.entity();
        cx.defer(move |cx| owner.update(cx, |this, cx| {
            this.create_frozen_traffic_inspector(protocol, snapshot, cx);
        }));
    }

    fn create_frozen_traffic_inspector(
        &mut self,
        protocol: &'static str,
        snapshot: Arc<FrozenTraffic>,
        cx: &mut Context<Self>,
    ) {
        if snapshot.rows.is_empty() {
            self.set_local_error_message("No retained traffic fits the inspection snapshot", cx);
            return;
        }
        let owner = cx.entity();
        let state = cx.update_window(self.window_handle, |_, window, cx| {
            let query = cx.new(|cx| {
                InputState::new(window, cx)
                    .localized_placeholder("Search snapshot text or hex:00 ff", window, cx)
                    .validate(|value, _| value.len() <= 256)
            });
            cx.new(|cx| {
                cx.subscribe(&query, |_, _, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::Change) {
                        cx.notify();
                    }
                })
                .detach();
                Inspector {
                    snapshot,
                    query,
                    selected: 0,
                }
            })
        });
        let state = match state {
            Ok(state) => state,
            Err(error) => {
                self.set_local_error_message(format!("Cannot open traffic inspector: {error}"), cx);
                return;
            }
        };
        let identity = uuid::Uuid::new_v4();
        self.open_deferred_dialog(cx, move |dialog, window, cx| {
            let data = state.read(cx);
            let snapshot = data.snapshot.clone();
            let query = TrafficQuery::new(&data.query.read(cx).value(), "", "All");
            let matches = query.as_ref().map(|q| snapshot.matching(q)).unwrap_or_default();
            let selected = data.selected;
            let row = snapshot.rows[selected].view();
            let preview = super::super::response_presentation::bounded_text(row.message);
            let mqtt = row.mqtt_metadata.map(|metadata| format!("; MQTT {metadata:?}")).unwrap_or_default();
            let meta = format!("Row {} | {} | {} | {} | {} bytes{}", selected + 1, row.time, row.source, row.destination.unwrap_or("no event/topic"), row.bytes.map_or(row.message.len(), <[u8]>::len), mqtt);
            let reusable = row.bytes.is_some_and(|bytes| bytes.len() <= rustman_application::payloads::MAX_PAYLOAD_BYTES) && matches!(row.semantics, "websocket-text-frame" | "websocket-binary-frame" | "mqtt-payload" | "tcp-stream-fragment" | "udp-datagram" | "serial-stream-fragment" | "socketio-single-json-argument");
            let layout = ui_layout::DialogLayout::new(window.viewport_size(), px(960.));
            let mut body = layout.content().gap_2()
                .child(format!("{}: frozen at {} ({} rows, {} bytes, {} skipped by capture limit)", protocol, snapshot.captured_at, snapshot.rows.len(), snapshot.retained_bytes, snapshot.skipped))
                .child("Receiving continues. Earlier evicted traffic cannot be recovered. This is retained data, not complete history; display text may be truncated or lossy.")
                .child(Input::new(&data.query).prefix(Icon::new(IconName::Search)).cleanable(true))
                .child(h_flex().gap_2().items_center().flex_wrap()
                    .child(format!("{} matches{}", matches.len(), if matches.contains(&selected) { "" } else { "; selected row is outside filter" }))
                    .children([false, true].into_iter().map(|forward| {
                        let state = state.clone(); let matches = matches.clone();
                        Button::new(if forward { "frozen-next" } else { "frozen-previous" }).label(if forward { tr("Next") } else { tr("Previous") }).disabled(matches.is_empty())
                            .on_click(move |_, _, cx| state.update(cx, |state, cx| {
                                state.selected = if forward { matches.iter().find(|index| **index > state.selected).or(matches.first()) }
                                    else { matches.iter().rev().find(|index| **index < state.selected).or(matches.last()) }.copied().unwrap_or(state.selected);
                                cx.notify();
                            }))
                    }))
                    .children([false, true].into_iter().map(|example| {
                        let owner = owner.clone(); let snapshot = snapshot.clone();
                        Button::new(if example { "frozen-store-example" } else { "frozen-load-draft" })
                            .label(if example { "Store as example..." } else { "Load payload..." }).disabled(!reusable)
                            .tooltip("Retained data frames, MQTT, TCP/Serial fragments, UDP or one canonical Socket.IO JSON argument; disconnect before replacement. SSE, ACKs, multi-argument and attachment envelopes are inspection-only.")
                            .on_click(move |_, window, cx| owner.update(cx, |view, cx| {
                                match super::reuse::capture(snapshot.rows[selected].view()) {
                                    Ok(payload) => view.review_captured_payload(payload, example, window, cx),
                                    Err(error) => view.set_local_error_message(error, cx),
                                }
                            }))
                    }))
                    .child(Button::new("frozen-open-examples").label(tr("Examples...")).on_click({
                        let owner = owner.clone(); move |_, window, cx| owner.update(cx, |view, cx| { window.close_dialog(cx); view.open_payload_examples(window, cx); })
                    }))
                    .child(Button::new("frozen-copy").label(tr("Copy text")).on_click({
                        let owner = owner.clone(); let snapshot = snapshot.clone();
                        move |_, _, cx| owner.update(cx, |this, cx| this.copy_realtime_log_payload(snapshot.rows[selected].view().message.to_owned(), "Frozen traffic text", cx))
                    }))
                    .child(Button::new("frozen-export").label(tr("Export snapshot")).on_click({
                        let owner = owner.clone(); let snapshot = snapshot.clone();
                        move |_, _, cx| owner.update(cx, |this, cx| {
                            match snapshot.export(protocol) {
                                Ok(bytes) => this.prompt_write_bytes_file(bytes, "frozen-traffic.json".into(), "save", "Frozen traffic", cx),
                                Err(error) => this.set_local_error_message(error, cx),
                            }
                        })
                    })))
                .child(meta)
                .child(format!("Semantics: {}. Preview: {} of {} retained text bytes; copy/export use all retained data.", row.semantics, preview.len(), row.message.len()));
            if let Err(error) = query { body = body.child(div().text_color(cx.theme().danger).child(error)); }
            layout.frame(dialog).title(tr("Frozen traffic inspector"))
                .child(body)
                .child(layout.pane(px(300.)).child(TextView::markdown(
                    ElementId::Name(format!("frozen-{identity}-{selected}").into()),
                    markdown_code_block("text", preview)
                ).scrollable(true).selectable(true)))
        });
    }
}
