use super::*;
use gpui_kit::component::text::TextView;
use rustman_iot_application::acquisition::{comparison::ValueComparison, AcquiredRow};
use std::{fmt::Write, sync::Arc};

fn row_summary(row: Option<&AcquiredRow>) -> String {
    let Some(row) = row else {
        return "Absent (not zero or null)".into();
    };
    let value = serde_json::to_string(&row.value).unwrap_or_default();
    let raw = serde_json::to_string(&row.raw).unwrap_or_default();
    let short = |text: &str| text.chars().take(180).collect::<String>();
    format!("{} | {} | unit {:?} | {} | enabled {}\n  Status: {}\n  Value: {}\n  Raw: {}\n  Received: {:?}; source: {:?}; server: {:?}",
        short(&row.name), short(&row.target), row.unit, row.data_type, row.enabled,
        row.status, short(&value), short(&raw), row.received_unix_ms,
        row.source_timestamp, row.server_timestamp)
}

impl RustmanAppView {
    pub(super) fn open_value_comparison(
        &mut self,
        baseline: Arc<ValueCapture>,
        current: Arc<ValueCapture>,
        cx: &mut Context<Self>,
    ) {
        let comparison = match ValueComparison::between(baseline, current) {
            Ok(value) => Arc::new(value),
            Err(error) => {
                self.set_local_error_message(error, cx);
                return;
            }
        };
        let mut summary = String::new();
        for row in &comparison.rows {
            let _ = writeln!(
                summary,
                "{}: {}\nDefinition: {}; value: {}; status: {}; time: {}\nBefore: {}\nAfter: {}\n",
                row.label(),
                row.id,
                row.definition_changed,
                row.value_changed,
                row.status_changed,
                row.timestamps_changed,
                row_summary(row.before.map(|i| &comparison.baseline.rows[i])),
                row_summary(row.after.map(|i| &comparison.current.rows[i]))
            );
        }
        let owner = cx.entity();
        let identity = uuid::Uuid::new_v4();
        self.open_deferred_dialog(cx, move |dialog, window, _| {
            let layout = ui_layout::DialogLayout::new(window.viewport_size(), px(900.));
            let export_owner = owner.clone(); let export = comparison.clone();
            let clear_owner = owner.clone();
            layout.frame(dialog).title(tr("Frozen value comparison"))
                .child(layout.content().gap_2()
                    .child(format!("{} / {} | {} points", comparison.current.protocol, comparison.current.source, comparison.rows.len()))
                    .child(format!("Baseline: {} ms | Current: {} ms", comparison.baseline.captured_unix_ms, comparison.current.captured_unix_ms))
                    .child("Cached, non-atomic snapshots. No reads or writes. Missing, status and timestamp differences are separate. Display text is bounded and fields stop at 180 characters; JSON includes all rows and exact typed values.")
                    .child(h_flex().gap_2()
                        .child(Button::new("comparison-export").label(tr("Export comparison JSON")).on_click(move |_, _, cx| {
                            export_owner.update(cx, |this, cx| match export.json() {
                                Ok(bytes) => this.prompt_write_bytes_file(bytes, "value-comparison.json".into(), "save", "Frozen value comparison", cx),
                                Err(error) => this.set_local_error_message(error, cx),
                            });
                        }))
                        .child(Button::new("comparison-clear").label(tr("Clear baseline")).on_click(move |_, window, cx| {
                            clear_owner.update(cx, |this, cx| {
                                this.industrial.value_baseline = None;
                                this.set_local_toast_message("Baseline cleared; acquisition unchanged", cx);
                            });
                            window.close_dialog(cx);
                        }))))
                .child(layout.pane(px(350.)).child(TextView::markdown(
                    ElementId::Name(format!("comparison-{identity}").into()),
                    markdown_code_block("text", super::super::response_presentation::bounded_text(&summary))
                ).scrollable(true).selectable(true)))
        });
    }
}
