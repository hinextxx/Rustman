use super::{response_inspection::ResponseTarget, *};
use crate::gui::response_captures::{Action, Command, ResultData, Update};
use gpui_kit::component::{
    Disableable,
    dialog::{DialogClose, DialogFooter},
    input::Input,
    label::Label,
    list::ListItem,
    text::TextView,
};
use rustman_application::{
    domain::{
        CaptureId, WorkspaceId,
        response_capture::{CaptureMetadata, CaptureSource, MAX_BODY_BYTES, ResponseCapture},
    },
    response_captures::CaptureIndex,
};
use std::{path::PathBuf, sync::Arc};
mod file_actions;

pub(super) struct CaptureState {
    operation: uuid::Uuid,
    workspace: (WorkspaceId, PathBuf),
    name: Entity<InputState>,
    frozen: Option<Arc<ResponseCapture>>,
    unavailable: Option<String>,
    index: Option<CaptureIndex>,
    selected: Option<Arc<ResponseCapture>>,
    busy: bool,
    reload_required: bool,
    error: Option<String>,
    frozen_was_saved: bool,
    delete_review: Option<(CaptureId, rustman_application::records::RecordRevision)>,
}
impl CaptureState {
    fn saved(&self) -> bool {
        self.frozen_was_saved
            || self.frozen.as_ref().is_some_and(|capture| {
                self.index.as_ref().is_some_and(|index| {
                    index
                        .entries
                        .iter()
                        .any(|entry| entry.id == capture.metadata.id)
                })
            })
    }
}

fn freeze(
    view: &RustmanAppView,
    target: ResponseTarget,
    workspace: WorkspaceId,
) -> Result<ResponseCapture, String> {
    if target == ResponseTarget::Rest && view.active_request().is_pending {
        return Err(
            "Request is active; inspect saved captures now, or wait before capturing a new result"
                .into(),
        );
    }
    let response = target.response(view);
    if response.status_code == 0 {
        return Err("No received response is available to capture".into());
    }
    if let Some(notice) = response.retention_notice {
        return Err(notice.into());
    }
    if response.headers.len() > 256
        || response
            .headers
            .iter()
            .map(|(name, value)| name.len() + value.len())
            .sum::<usize>()
            > rustman_application::domain::response_capture::MAX_HEADER_BYTES
    {
        return Err("Retained headers exceed capture limits (256 entries / 64 KiB)".into());
    }
    let body = if let Some(binary) = view
        .rest
        .binary_response
        .as_ref()
        .filter(|_| target == ResponseTarget::Rest)
    {
        let bytes = binary.bytes()?;
        if bytes.len() > MAX_BODY_BYTES {
            return Err(
                "Body exceeds the 1 MiB capture limit; partial capture is not allowed".into(),
            );
        }
        bytes.to_vec()
    } else if let Some(image) = &response.image {
        if image.bytes.len() > MAX_BODY_BYTES {
            return Err("Image exceeds the 1 MiB capture limit".into());
        }
        image.bytes.clone()
    } else {
        let size = response.raw_lines.iter().map(String::len).sum::<usize>()
            + response.raw_lines.len().saturating_sub(1);
        if size > MAX_BODY_BYTES {
            return Err(
                "Text exceeds the 1 MiB capture limit; partial capture is not allowed".into(),
            );
        }
        response.raw_lines.join("\n").into_bytes()
    };
    let capture = ResponseCapture {
        metadata: CaptureMetadata {
            id: CaptureId::new(),
            workspace,
            name: "Response capture".into(),
            captured_at_ms: chrono::Utc::now()
                .timestamp_millis()
                .try_into()
                .map_err(|_| "System timestamp is unavailable")?,
            source: if target == ResponseTarget::Rest {
                CaptureSource::HttpRetainedResult
            } else {
                CaptureSource::GraphqlRetainedText
            },
            status: response.status_code,
            headers: response.headers.clone(),
        },
        body,
    };
    capture.validate()?;
    Ok(capture)
}

fn preview(capture: &ResponseCapture) -> String {
    let body = match std::str::from_utf8(&capture.body) {
        Ok(text) => {
            let mut end = text.len().min(16 * 1024);
            while !text.is_char_boundary(end) {
                end -= 1;
            }
            text[..end].to_owned()
        }
        Err(_) => capture
            .body
            .iter()
            .take(4096)
            .map(|byte| format!("{byte:02X} "))
            .collect(),
    };
    let headers = capture
        .metadata
        .headers
        .iter()
        .take(32)
        .map(|(key, value)| {
            format!(
                "{}: {}",
                key.chars().take(128).collect::<String>(),
                value.chars().take(512).collect::<String>()
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    format!(
        "{}\nHTTP status: {}\nCaptured at Unix ms: {}\nRetained body: {} bytes\n\nHeaders (first 32, bounded values):\n{headers}\n\nBody preview (16 KiB UTF-8 or 4096 binary bytes as Hex):\n{body}",
        capture.metadata.source.label(),
        capture.metadata.status,
        capture.metadata.captured_at_ms,
        capture.body.len()
    )
}

impl RustmanAppView {
    pub(super) fn response_captures_button(
        &self,
        target: ResponseTarget,
        cx: &Context<Self>,
    ) -> Button {
        Button::new("saved-response-captures")
            .small()
            .ghost()
            .label(tr("Captures"))
            .tooltip("Inspect saved captures without sending; explicitly save a retained response")
            .on_click(cx.listener(move |view, _, window, cx| {
                view.open_response_captures(target, window, cx)
            }))
    }

    pub(super) fn open_response_captures(
        &mut self,
        target: ResponseTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(workspace) = self.workspaces.identity() else {
            return;
        };
        if self.workspaces.frozen || self.shutdown_pending {
            return;
        }
        let frozen = freeze(self, target, workspace.0);
        let name = cx.new(|cx| {
            InputState::new(window, cx)
                .localized_placeholder("Capture name (1-128 bytes)", window, cx)
                .validate(|text, _| text.len() <= 128)
        });
        let state = cx.new(|_| CaptureState {
            operation: uuid::Uuid::new_v4(),
            workspace,
            name,
            unavailable: frozen.as_ref().err().cloned(),
            frozen: frozen.ok().map(Arc::new),
            index: None,
            selected: None,
            busy: false,
            frozen_was_saved: false,
            delete_review: None,
            reload_required: false,
            error: None,
        });
        self.response_captures = Some(state.downgrade());
        self.request_response_captures(&state, Action::List, cx);
        let owner = cx.entity();
        self.open_deferred_dialog(cx, move |dialog, window, cx| {
            let layout = ui_layout::DialogLayout::new(window.viewport_size(), px(820.));
            let data = state.read(cx);
            let saved = data.saved();
            let mut body = layout.content().gap_2()
                .child(Label::new("Opt-in immutable snapshots, separate from History and request definitions. Headers/body may include passwords, tokens and cookies. Stored as private plaintext in this workspace; not encrypted or redacted. Current workspace archives and collection exports exclude captures.").text_sm().whitespace_normal())
                .child(Label::new("1 MiB body / 2 MiB stored document; 128 captures / 32 MiB stored total. Complete retained results only, not wire captures. No request, script or connection is executed.").text_xs().whitespace_normal());
            if let Some(frozen) = &data.frozen {
                body = body.child(Label::new(format!("Frozen when this dialog opened: {} / status {} / {} body bytes / {} headers. New responses do not replace this frozen content.",
                    frozen.metadata.source.label(), frozen.metadata.status, frozen.body.len(), frozen.metadata.headers.len())).text_sm().whitespace_normal())
                    .child(Input::new(&data.name).w_full().disabled(data.busy || saved));
            }
            if let Some(error) = &data.unavailable { body = body.child(Label::new(error.clone()).whitespace_normal()); }
            if let Some(error) = &data.error { body = body.child(Label::new(error.clone()).text_color(cx.theme().danger).whitespace_normal()); }
            if saved { body = body.child("This frozen response was already saved. Reopen Captures to create another snapshot; deleted identities are never reused."); }
            if data.busy { body = body.child(tr("Waiting for storage...")); }
            if let Some(index) = &data.index {
                body = body.child(format!("{} captures / {} stored bytes. Select Inspect to load one body.", index.entries.len(), index.stored_bytes()));
                for entry in index.entries.iter().rev() {
                    let inspect_owner = owner.clone(); let inspect_state = state.clone(); let id = entry.id;
                    let delete_owner = owner.clone(); let delete_state = state.clone();
                    let revision = index.revision;
                    body = body.child(ListItem::new(ElementId::Name(format!("capture-{id}").into())).child(
                        h_flex().min_w_0().gap_2().items_center()
                            .child(div().flex_1().min_w_0().child(Label::new(format!("{} / status {} / {} B / captured {}", entry.name, entry.status, entry.body_bytes, entry.captured_at_ms)).whitespace_normal()))
                            .child(Button::new(ElementId::Name(format!("inspect-{id}").into())).small().label(tr("Inspect")).disabled(data.busy)
                                .on_click(move |_, _, cx| inspect_owner.update(cx, |this, cx| this.request_response_captures(&inspect_state, Action::Inspect(id), cx))))
                            .child(Button::new(ElementId::Name(format!("review-delete-{id}").into())).small().ghost().label(tr("Review delete"))
                                .disabled(data.busy || data.reload_required).on_click(move |_, _, cx| {
                                    delete_state.update(cx, |state, cx| { state.delete_review = revision.map(|revision| (id, revision)); cx.notify(); });
                                    delete_owner.update(cx, |_, cx| cx.notify());
                                }))));
                }
            }
            if let Some(selected) = &data.selected {
                let baseline_owner = owner.clone(); let baseline_state = state.clone(); let baseline = selected.clone();
                let export_owner = owner.clone(); let export_state = state.clone(); let export = selected.clone();
                body = body.child(Label::new(format!("Inspecting '{}'. Export includes complete headers/body as plaintext; share only deliberately. Text comparison supports 64 KiB / 2000 lines and preserves the saved capture.", selected.metadata.name)).text_sm().whitespace_normal())
                    .child(h_flex().gap_2().flex_wrap()
                        .child(Button::new("saved-capture-baseline").label(tr("Use as comparison baseline")).disabled(data.busy)
                            .on_click(move |_, _, cx| baseline_owner.update(cx, |this, cx| {
                                if this.workspaces.identity().as_ref() != Some(&baseline_state.read(cx).workspace) || this.workspaces.frozen { return; }
                                if let Err(error) = this.use_saved_capture_baseline(&baseline, cx) {
                                    baseline_state.update(cx, |state, cx| { state.error = Some(error.into()); cx.notify(); }); cx.notify();
                                }
                            })))
                        .child(Button::new("export-saved-capture").label(tr("Export capture...")).disabled(data.busy)
                            .on_click(move |_, _, cx| export_owner.update(cx, |this, cx| this.prompt_capture_export(&export_state, export.clone(), cx)))));
                let text: SharedString = markdown_code_block("text", &preview(selected)).into();
                body = body.child(layout.pane(px(220.)).child(TextView::markdown(
                    ElementId::Name(format!("capture-preview-{}", selected.metadata.id).into()), text).selectable(true).scrollable(true)));
            }
            let reload_owner = owner.clone(); let reload_state = state.clone();
            let save_owner = owner.clone(); let save_state = state.clone();
            let review = data.delete_review;
            if let Some((id, _)) = review {
                let name = data.index.as_ref().and_then(|index| index.entries.iter().find(|entry| entry.id == id)).map(|entry| entry.name.as_str()).unwrap_or("Unavailable capture");
                body = body.child(Label::new(format!("Delete '{name}' [{id}] permanently? Only this saved response capture is removed; requests and History remain unchanged. Confirm in the footer or cancel.")).text_color(cx.theme().danger).whitespace_normal());
            }
            let delete_owner = owner.clone(); let delete_state = state.clone();
            let cancel_owner = owner.clone(); let cancel_state = state.clone();
            layout.frame(dialog).title(tr("Saved response captures"))
                .child(layout.scrolling_form(px(440.)).child(body))
                .footer(DialogFooter::new()
                    .child(DialogClose::new().child(Button::new("close-captures").label(tr("Close"))))
                    .child(Button::new("reload-captures").label(tr("Reload / reconcile")).disabled(data.busy)
                        .on_click(move |_, _, cx| reload_owner.update(cx, |this, cx| this.request_response_captures(&reload_state, Action::List, cx))))
                    .child(Button::new("save-response-capture").primary().label(tr("Save frozen response"))
                        .disabled(data.busy || data.reload_required || data.frozen.is_none() || data.index.is_none() || saved || review.is_some())
                        .on_click(move |_, _, cx| save_owner.update(cx, |this, cx| this.save_response_capture(&save_state, cx))))
                    .when_some(review, |footer, (id, expected)| footer
                        .child(Button::new("cancel-capture-delete").label(tr("Cancel delete")).disabled(data.busy).on_click(move |_, _, cx| {
                            cancel_state.update(cx, |state, cx| { state.delete_review = None; cx.notify(); }); cancel_owner.update(cx, |_, cx| cx.notify());
                        }))
                        .child(Button::new("confirm-capture-delete").danger().label(tr("Confirm delete")).disabled(data.busy || data.reload_required)
                            .on_click(move |_, _, cx| delete_owner.update(cx, |this, cx| this.request_response_captures(&delete_state, Action::Delete { expected, id }, cx))))))
        });
    }

    fn save_response_capture(&mut self, state: &Entity<CaptureState>, cx: &mut Context<Self>) {
        let data = state.read(cx);
        if data.busy || data.reload_required || data.saved() {
            return;
        }
        let (Some(frozen), Some(index)) = (&data.frozen, &data.index) else {
            return;
        };
        let mut capture = (**frozen).clone();
        capture.metadata.name = data.name.read(cx).value().trim().to_owned();
        if let Err(error) = capture.validate() {
            state.update(cx, |state, cx| {
                state.error = Some(error.into());
                cx.notify();
            });
            cx.notify();
            return;
        }
        self.request_response_captures(
            state,
            Action::Save {
                expected: index.revision,
                capture: Arc::new(capture),
            },
            cx,
        );
    }

    fn request_response_captures(
        &mut self,
        state: &Entity<CaptureState>,
        action: Action,
        cx: &mut Context<Self>,
    ) {
        let data = state.read(cx);
        if data.busy {
            return;
        }
        if self.workspaces.identity().as_ref() != Some(&data.workspace)
            || self.workspaces.frozen
            || self.shutdown_pending
        {
            self.set_local_error_message("Workspace changed; reopen captures", cx);
            return;
        }
        let operation = uuid::Uuid::new_v4();
        if self.queue_gui_intent(
            GuiIntent::ResponseCaptures(Command {
                operation,
                workspace: data.workspace.0,
                action,
            }),
            cx,
        ) {
            state.update(cx, |state, cx| {
                state.operation = operation;
                state.busy = true;
                state.error = None;
                cx.notify();
            });
            cx.notify();
        }
    }

    pub(super) fn apply_response_captures(&mut self, update: Update, cx: &mut Context<Self>) {
        let Some(state) = self
            .response_captures
            .as_ref()
            .and_then(WeakEntity::upgrade)
        else {
            return;
        };
        if state.read(cx).operation != update.operation
            || self.workspaces.identity().as_ref() != Some(&state.read(cx).workspace)
        {
            return;
        }
        state.update(cx, |state, cx| {
            state.busy = false;
            match update.result {
                Ok(ResultData::Index(index)) => {
                    state.frozen_was_saved |= state.frozen.as_ref().is_some_and(|capture| {
                        index
                            .entries
                            .iter()
                            .any(|entry| entry.id == capture.metadata.id)
                    });
                    if state.selected.as_ref().is_some_and(|capture| {
                        !index
                            .entries
                            .iter()
                            .any(|entry| entry.id == capture.metadata.id)
                    }) {
                        state.selected = None;
                    }
                    state.delete_review = None;
                    state.index = Some(index);
                    state.reload_required = false;
                    state.error = None;
                }
                Ok(ResultData::Capture(capture)) => {
                    state.selected = Some(capture);
                }
                Err(error) => {
                    state.error = Some(format!(
                        "{error}. Reload to reconcile before saving again; no automatic retry."
                    ));
                    state.reload_required = true;
                }
            }
            cx.notify();
        });
        cx.notify();
    }
}
