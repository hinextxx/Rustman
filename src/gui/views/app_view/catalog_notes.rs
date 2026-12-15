use super::*;
use crate::gui::catalog_notes::{Command, Notes, Update};
use gpui_kit::component::{
    Disableable, StyledExt as _, WindowExt as _,
    dialog::DialogFooter,
    input::{Editor, EditorState, InputEvent},
    label::Label,
};
use rustman_application::domain::{CollectionId, RequestId, WorkspaceId, catalog::Member};

pub(super) struct NotesState {
    operation: uuid::Uuid,
    workspace: (WorkspaceId, std::path::PathBuf),
    target: Member,
    editor: Entity<EditorState>,
    baseline: Option<Notes>,
    busy: bool,
    applying: bool,
    notice: Option<&'static str>,
    error: Option<String>,
    confirm_discard: bool,
    _subscription: Subscription,
}

impl RustmanAppView {
    pub(super) fn open_request_notes(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(_), Ok(request)) = (self.workspaces.identity(), id.parse::<RequestId>()) else {
            self.set_local_error_message("Create or save a real request before adding notes", cx);
            return;
        };
        if self.active_module == AppModule::Rest
            && self.rest.active_request_id.parse::<RequestId>().is_ok()
            && !self.flush_active_rest_request(cx)
        {
            return;
        }
        self.open_catalog_notes(Member::Request { id: request }, window, cx);
    }

    pub(super) fn open_collection_notes(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Ok(id) = id.parse::<CollectionId>() else {
            return;
        };
        self.open_catalog_notes(Member::Collection { id }, window, cx);
    }

    fn open_catalog_notes(&mut self, target: Member, window: &mut Window, cx: &mut Context<Self>) {
        let Some(workspace) = self.workspaces.identity() else {
            return;
        };
        let is_request = matches!(target, Member::Request { .. });
        let editor = cx.new(|cx| {
            EditorState::new(window, cx)
                .language("markdown")
                .soft_wrap(true)
                .placeholder(
                    tr("Purpose, expected behavior, and manual setup (Markdown source; 16 KiB max)"),
                )
        });
        let subscription = cx.subscribe(&editor, |_, _, _: &InputEvent, cx| cx.notify());
        let state = cx.new(|_| NotesState {
            operation: uuid::Uuid::new_v4(),
            workspace,
            target,
            editor,
            baseline: None,
            busy: false,
            applying: false,
            notice: None,
            error: None,
            confirm_discard: false,
            _subscription: subscription,
        });
        self.catalog_notes = Some(state.downgrade());
        self.catalog_notes_command(&state, false, cx);
        let owner = cx.entity();
        self.open_deferred_dialog(cx, move |dialog, window, cx| {
            let layout = ui_layout::DialogLayout::new(window.viewport_size(), px(800.));
            let data = state.read(cx);
            let dirty = data.baseline.as_ref().is_some_and(|base| base.text != data.editor.read(cx).value().as_ref());
            let mut body = layout.content().gap_2()
                .child(Label::new(format!("{} / 16384 bytes", data.editor.read(cx).value().len())).text_xs())
                .child(Label::new("Documentation only. Markdown source stays local: images, HTML and links are not rendered, fetched or executed. Never inserted into headers, body or scripts. Notes may contain sensitive information and are included in native exports.").text_sm().whitespace_normal())
                .child(Label::new(if is_request { "Apply to draft stores recovery input; use the request's Save action to update its saved definition. Closing before Apply discards this editor's changes." } else { "Save notes updates only this collection's documentation. Closing before Save discards this editor's changes. No request is edited or executed." }).text_sm().whitespace_normal());
            if let Some(base) = &data.baseline { body = body.child(Label::new(base.name.clone()).font_semibold()); }
            if data.busy { body = body.child(tr("Waiting for storage...")); }
            if let Some(notice) = data.notice { body = body.child(notice); }
            if let Some(error) = &data.error { body = body.child(Label::new(format!("{error}. Input is retained. Copy it if needed; close and reopen to reconcile before another Apply.")).whitespace_normal().text_color(cx.theme().danger)); }
            body = body.child(layout.pane(px(300.)).child(Editor::new(&data.editor).h_full().w_full()
                .disabled(data.busy || data.baseline.is_none()).readonly(data.error.is_some())));
            if data.confirm_discard && dirty { body = body.child("This editor has unapplied changes. Confirm discard to close; the item is unchanged."); }
            let apply_owner = owner.clone(); let apply_state = state.clone();
            let close_owner = owner.clone(); let close_state = state.clone();
            let copy_state = state.clone();
            layout.frame(dialog).title(if is_request { "Request notes" } else { "Collection notes" }).keyboard(false).overlay_closable(false).close_button(false)
                .child(layout.scrolling_form(px(420.)).child(body))
                .footer(DialogFooter::new()
                    .child(Button::new("copy-request-notes").label(tr("Copy source")).disabled(data.busy)
                        .on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(copy_state.read(cx).editor.read(cx).value().to_string()))))
                    .child(Button::new("close-request-notes").label(if data.confirm_discard && dirty { tr("Confirm discard") } else { tr("Close") }).disabled(data.busy)
                        .on_click(move |_, window, cx| {
                            let data = close_state.read(cx);
                            let dirty = data.baseline.as_ref().is_some_and(|base| base.text != data.editor.read(cx).value().as_ref());
                            if dirty && !data.confirm_discard {
                                close_state.update(cx, |state, cx| { state.confirm_discard = true; cx.notify(); });
                                close_owner.update(cx, |_, cx| cx.notify());
                            } else { window.close_dialog(cx); }
                        }))
                    .child(Button::new("apply-request-notes").primary().label(if is_request { tr("Apply to draft") } else { tr("Save notes") })
                        .disabled(data.busy || !dirty || data.error.is_some())
                        .on_click(move |_, _, cx| apply_owner.update(cx, |this, cx| this.catalog_notes_command(&apply_state, true, cx)))))
        });
    }

    fn catalog_notes_command(
        &mut self,
        state: &Entity<NotesState>,
        applying: bool,
        cx: &mut Context<Self>,
    ) {
        let data = state.read(cx);
        if data.busy
            || self.workspaces.frozen
            || self.shutdown_pending
            || self.workspaces.identity().as_ref() != Some(&data.workspace)
        {
            return;
        }
        let replacement = if applying {
            let Some(base) = &data.baseline else {
                return;
            };
            let text = data.editor.read(cx).value().to_string();
            if let Err(error) = rustman_application::notes::validate(&text) {
                self.set_local_error_message(error.to_string(), cx);
                return;
            }
            Some((base.revision, text))
        } else {
            None
        };
        let operation = uuid::Uuid::new_v4();
        if self.queue_gui_intent(
            GuiIntent::CatalogNotes(Command {
                operation,
                workspace: data.workspace.0,
                target: data.target.clone(),
                replacement,
            }),
            cx,
        ) {
            state.update(cx, |state, cx| {
                state.operation = operation;
                state.busy = true;
                state.applying = applying;
                state.notice = None;
                state.confirm_discard = false;
                cx.notify();
            });
            cx.notify();
        }
    }

    pub(super) fn apply_catalog_notes(&mut self, update: Update, cx: &mut Context<Self>) {
        let Some(state) = self.catalog_notes.as_ref().and_then(WeakEntity::upgrade) else {
            return;
        };
        if state.read(cx).operation != update.operation
            || self.workspaces.identity().as_ref() != Some(&state.read(cx).workspace)
        {
            return;
        }
        let _ = cx.update_window(self.window_handle, |_, window, cx| state.update(cx, |state, cx| {
            state.busy = false;
            match update.result {
                Ok(notes) => {
                    state.editor.update(cx, |editor, cx| editor.set_value(notes.text.clone(), window, cx));
                    state.baseline = Some(notes);
                    state.notice = Some(if state.applying { if matches!(state.target, Member::Request { .. }) { "Applied to the request draft. Save the request explicitly to update its saved definition." } else { "Collection notes saved." } } else { "Loaded current documentation." });
                }
                Err(error) => state.error = Some(error),
            }
            cx.notify();
        }));
        cx.notify();
    }
}
