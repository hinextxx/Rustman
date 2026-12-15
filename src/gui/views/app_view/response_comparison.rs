use super::response_inspection::ResponseTarget;
use super::*;
use gpui_kit::component::{Disableable, WindowExt as _, text::TextView, input::Input};
use rustman_application::response_comparison::ResponseBaseline;

#[derive(Default)]
pub(super) struct ComparisonState {
    baseline: Option<ResponseBaseline>,
    label: Option<String>,
    workspace: Option<(rustman_application::domain::WorkspaceId, std::path::PathBuf)>,
    task: Option<Task<()>>,
}

fn capture(
    target: ResponseTarget,
    view: &RustmanAppView,
) -> Result<ResponseBaseline, &'static str> {
    let response = target.response(view);
    ResponseBaseline::capture(
        response.status_code,
        &response.headers,
        &response.raw_lines,
        target.complete_text(view),
    )
}

impl RustmanAppView {
    pub(super) fn use_saved_capture_baseline(&mut self, capture: &rustman_application::domain::response_capture::ResponseCapture, cx: &mut Context<Self>) -> Result<(), &'static str> {
        let identity = self.workspaces.identity().ok_or("No workspace is active")?;
        let baseline = rustman_application::response_captures::comparison_baseline(capture, identity.0)?;
        self.response_comparison.task = None;
        self.response_comparison.baseline = Some(baseline);
        self.response_comparison.label = Some(format!("Saved capture '{}' [{}], captured at Unix {} ms. An in-memory copy; later deletion does not change this baseline.", capture.metadata.name, capture.metadata.id, capture.metadata.captured_at_ms));
        self.response_comparison.workspace = Some(identity);
        self.set_local_toast_message("Saved capture selected as read-only baseline. Use Compare on a retained response; the saved capture is unchanged.", cx);
        Ok(())
    }
    pub(super) fn open_response_comparison(
        &mut self,
        target: ResponseTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let identity = self.workspaces.identity();
        if self.response_comparison.workspace != identity {
            self.response_comparison = ComparisonState::default();
        }
        let has_baseline = self.response_comparison.baseline.is_some();
        let baseline_label = self.response_comparison.label.clone();
        let view = cx.entity();
        let exclusions = cx.new(|cx| InputState::new(window, cx)
            .placeholder("Exclusions: [\"/timestamp\", \"/requestId\"]").validate(|s, _| s.len() <= 8192));
        self.open_deferred_dialog(cx,move |dialog,window,_| {
            let capture = view.clone(); let compare = view.clone(); let clear = view.clone(); let structure = view.clone();
            let selection = exclusions.clone();
            ui_layout::DialogLayout::new(window.viewport_size(), px(780.)).frame(dialog).title(tr("Response comparison"))
                .child("One explicit baseline per workspace session. Complete retained text only, up to 64 KiB / 2000 lines. Headers and bodies may contain secrets. Nothing is saved or sent.")
                .child(Input::new(&exclusions))
                .child("Optional JSON array of up to 16 pointers. Each must exist in both snapshots; no root or overlapping exclusions. Use ~1 for / and ~0 for ~. Arrays and number spellings remain exact.")
                .child(if has_baseline { "A baseline is retained. Capturing again replaces it." } else { "No baseline captured." })
                .when_some(baseline_label.clone(), |dialog, label| dialog.child(label))
                .child(h_flex().gap_2().flex_wrap()
                    .child(Button::new("capture-response-baseline").label(tr("Capture current response"))
                        .on_click(move |_,window,cx| { window.close_dialog(cx); capture.update(cx,|view,cx|view.capture_response_baseline(target,cx)); }))
                    .child(Button::new("compare-response-baseline").primary().label(tr("Compare to baseline")).disabled(!has_baseline)
                        .on_click(move |_,window,cx| { window.close_dialog(cx); compare.update(cx,|view,cx|view.compare_response_baseline(target,None,cx)); }))
                    .child(Button::new("compare-json-baseline").label(tr("Compare JSON structure")).disabled(!has_baseline)
                        .on_click(move |_,window,cx| {
                            let input = selection.read(cx).value();
                            let paths = if input.trim().is_empty() { Vec::new() } else {
                                match serde_json::from_str::<Vec<String>>(&input) {
                                    Ok(paths) => paths,
                                    Err(_) => { structure.update(cx, |view, cx| view.set_local_error_message("Enter exclusions as a JSON array of strings", cx)); return; }
                                }
                            };
                            window.close_dialog(cx); structure.update(cx,|view,cx|view.compare_response_baseline(target,Some(paths),cx));
                        }))
                    .child(Button::new("clear-response-baseline").label(tr("Clear baseline")).disabled(!has_baseline)
                        .on_click(move |_,window,cx| { window.close_dialog(cx); clear.update(cx,|view,cx| {
                            view.response_comparison = ComparisonState::default(); view.set_local_toast_message("Response baseline cleared",cx);
                        }); })))
        });
    }
    fn capture_response_baseline(&mut self, target: ResponseTarget, cx: &mut Context<Self>) {
        match capture(target, self) {
            Ok(baseline) => {
                self.response_comparison.task = None;
                self.response_comparison.baseline = Some(baseline);
                self.response_comparison.label = Some("Current retained response captured explicitly in this session.".into());
                self.response_comparison.workspace = self.workspaces.identity();
                self.set_local_toast_message("Captured response baseline in memory only", cx);
            }
            Err(error) => self.set_local_error_message(error, cx),
        }
    }
    fn compare_response_baseline(&mut self, target: ResponseTarget, excluded: Option<Vec<String>>, cx: &mut Context<Self>) {
        let identity = self.workspaces.identity();
        if self.response_comparison.workspace != identity {
            self.response_comparison = ComparisonState::default();
        }
        let Some(baseline) = self.response_comparison.baseline.clone() else {
            self.set_local_error_message("Capture a response baseline first", cx);
            return;
        };
        let current = match capture(target, self) {
            Ok(current) => current,
            Err(error) => {
                self.set_local_error_message(error, cx);
                return;
            }
        };
        let structural = excluded.is_some();
        self.response_comparison.task = Some(cx.spawn(async move |this,cx| {
            let content = cx.background_executor().spawn(async move {
                match excluded { Some(paths) => baseline.compare_json(&current, &paths), None => Ok(baseline.compare(&current)) }
            }).await;
            let _ = this.update(cx,|view,cx| {
                if view.workspaces.identity() != identity { return; }
                let content = match content { Ok(content) => content, Err(error) => {
                    view.set_local_error_message(format!("JSON comparison unavailable: {error}. Exact text comparison remains available."), cx); return;
                } };
                let id = ElementId::Name(format!("response-comparison-{}",uuid::Uuid::new_v4()).into());
                let text:SharedString = markdown_code_block("diff",&content).into();
                view.open_deferred_dialog(cx,move |dialog,window,_| {
                    let layout = ui_layout::DialogLayout::new(window.viewport_size(),px(900.));
                    layout.frame(dialog).title(tr("Frozen response comparison"))
                        .child(if structural { "Read-only JSON structural comparison. Explicit exclusions are shown in the result. Arrays and numeric spellings are not normalized. Exact text baseline is unchanged." }
                            else { "Read-only snapshot. Exact text, not semantic JSON. Header order is preserved; the bounded diff may approximate edit grouping. No automatic baseline update." })
                        .child(layout.pane(px(440.)).child(TextView::markdown(id.clone(),text.clone()).scrollable(true).selectable(true)))
                });
            });
        }));
    }
}
