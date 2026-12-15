mod comparison;
pub(super) struct Baseline {
    workspace: Option<(rustman_application::domain::WorkspaceId, std::path::PathBuf)>,
    capture: std::sync::Arc<rustman_iot_application::acquisition::ValueCapture>,
}
use super::*;
use crate::gui::industrial::{acquired_values, definition_exchange::PointTableFormat};
use gpui_kit::component::{Disableable, WindowExt, dialog::DialogButtonProps, label::Label, select::Select};
use rustman_iot_application::acquisition::{ValueCapture, ValueScope};

impl RustmanAppView {
    pub(super) fn export_acquired_values(&mut self, monitor: bool, cx: &mut Context<Self>) {
        let capture = if monitor {
            self.industrial.monitor.read(cx).capture_values(cx)
        } else {
            self.industrial.points.read(cx).capture_values(cx)
        };
        let capture = match capture {
            Ok(capture) => std::sync::Arc::new(capture),
            Err(error) => {
                self.set_local_error_message(error, cx);
                return;
            }
        };
        let workspace = self.workspaces.identity();
        let baseline = self.industrial.value_baseline.as_ref()
            .filter(|baseline| baseline.workspace == workspace).map(|v| v.capture.clone());
        let parent = cx.entity();
        self.defer_dialog_open(None, cx, move |window, cx| {
            let options = vec![format!("All ({})", capture.total_count), format!("Filtered ({})", capture.filtered_count),
                format!("Selected ({}; {} hidden)", capture.selected_count, capture.hidden_selected_count)];
            let scope = cx.new(|cx| SelectState::new(options, Some(IndexPath::default().row(0)), window, cx));
            let format = cx.new(|cx| SelectState::new(vec!["CSV", "JSON"], Some(IndexPath::default().row(0)), window, cx));
            window.open_alert_dialog(cx, move |dialog, window, _| {
            let scope = scope.clone();
            let format = format.clone();
            let layout = ui_layout::DialogLayout::new(window.viewport_size(), px(570.));
            let summary = format!("{} / {}\nCaptured at Unix {} ms. This capture stays frozen while acquisition continues.\n\nLatest cached values, not history or an atomic device snapshot. No network activity. Missing and stale values remain as shown.\n\nTyped numeric strings preserve precision. CSV guards formula-like text. Plaintext files may contain sensitive device data.",
                capture.protocol, capture.source, capture.captured_unix_ms);
            let parent = parent.clone();
            let capture = capture.clone();
            let baseline_owner = parent.clone(); let baseline_capture = capture.clone(); let workspace = workspace.clone();
            let compare_owner = parent.clone(); let current = capture.clone(); let baseline = baseline.clone();
            let comparison_workspace = workspace.clone();
            layout.frame(dialog).title(tr("Acquired values"))
                .child(h_flex().gap_2()
                    .child(Button::new("values-baseline").label(tr("Set baseline (all rows)")).on_click(move |_, window, cx| {
                        baseline_owner.update(cx, |this, cx| {
                            if this.workspaces.identity() != workspace { this.set_local_error_message("Workspace changed; recapture values", cx); return; }
                            this.industrial.value_baseline = Some(Baseline { workspace: workspace.clone(), capture: baseline_capture.clone() });
                            this.set_local_toast_message("Frozen baseline captured; no device operation", cx);
                        });
                        window.close_dialog(cx);
                    }))
                    .child(Button::new("values-compare").label(tr("Compare with baseline")).disabled(baseline.is_none()).on_click(move |_, window, cx| {
                        let Some(baseline) = baseline.clone() else { return; };
                        window.close_dialog(cx);
                        compare_owner.update(cx, |this, cx| {
                            if this.workspaces.identity() != comparison_workspace { this.set_local_error_message("Workspace changed; recapture values", cx); return; }
                            this.open_value_comparison(baseline, current.clone(), cx);
                        });
                    })))
                .child(layout.scrolling_form(px(330.)).gap_3()
                    .child(h_flex().gap_2().items_start()
                        .child(v_flex().flex_1().min_w_0().gap_1()
                            .child(Label::new(tr("Scope")).text_sm())
                            .child(Select::new(&scope).w_full()))
                        .child(v_flex().w(px(120.)).gap_1()
                            .child(Label::new(tr("Format")).text_sm())
                            .child(Select::new(&format).w_full())))
                    .child(Label::new(summary).text_sm().whitespace_normal()))
                .confirm().button_props(DialogButtonProps::default().show_cancel(true).ok_text(tr("Choose destination")))
                .on_ok(move |_, _, cx| {
                    let scope = match scope.read(cx).selected_index(cx).map(|i| i.row) {
                        Some(1) => ValueScope::Filtered,
                        Some(2) => ValueScope::Selected,
                        _ => ValueScope::All,
                    };
                    let format = if format.read(cx).selected_index(cx).is_some_and(|i| i.row == 1) { PointTableFormat::Json } else { PointTableFormat::Csv };
                    parent.update(cx, |this, cx| match capture.as_ref().clone().select(scope) {
                        Ok(capture) => { this.prompt_acquired_values(capture, format, cx); true }
                        Err(error) => { this.set_local_error_message(error, cx); false }
                    })
                })
            });
        });
    }

    fn prompt_acquired_values(
        &mut self,
        capture: ValueCapture,
        format: PointTableFormat,
        cx: &mut Context<Self>,
    ) {
        let count = capture.rows.len();
        let name = format!(
            "rustman-acquired-values-{}.{}",
            capture.captured_unix_ms,
            format.extension()
        );
        let picker = cx.prompt_for_new_path(&common::default_dialog_directory(), Some(&name));
        cx.spawn(async move |this, cx| {
            let path = match picker.await {
                Ok(Ok(Some(path))) => path,
                Ok(Ok(None)) => {
                    let _ = this.update(cx, |this, cx| {
                        this.set_local_toast_message("Value export canceled; no file written", cx)
                    });
                    return;
                }
                _ => {
                    let _ = this.update(cx, |this, cx| {
                        this.set_local_error_message(
                            "Could not select a value export destination",
                            cx,
                        )
                    });
                    return;
                }
            };
            let destination = path.clone();
            let result = cx
                .background_executor()
                .spawn(async move { acquired_values::export(&destination, format, &capture) })
                .await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(()) => this.set_local_toast_message(
                    format!("Exported {count} captured rows: {}", path.display()),
                    cx,
                ),
                Err(error) => {
                    this.set_local_error_message(format!("Value export failed: {error}"), cx)
                }
            });
        })
        .detach();
    }
}
