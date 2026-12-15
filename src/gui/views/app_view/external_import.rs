//! One staged review surface for external files and pasted cURL commands.
use super::*;
mod catalog;
use crate::gui::external_import::{Command, Report, Source, Update, EntrySelection};
use gpui_kit::component::{
    Disableable, StyledExt as _, WindowExt as _,
    checkbox::Checkbox,
    input::{Editor, EditorState},
    label::Label,
};
use rustman_application::{
    domain::WorkspaceId,
    import::review::{Format, Severity},
};

pub(super) struct ImportState {
    operation: uuid::Uuid,
    workspace: (WorkspaceId, std::path::PathBuf),
    format: Format,
    catalog: Option<catalog::Explorer>,
    path: Option<std::path::PathBuf>,
    source: Source,
    editor: Entity<EditorState>,
    as_copies: bool,
    busy: bool,
    submitting: bool,
    reload_required: bool,
    report: Option<Report>,
    error: Option<String>,
}

impl RustmanAppView {
    pub(super) fn open_external_import(
        &mut self,
        format: Format,
        path: Option<std::path::PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(workspace) = self.workspaces.identity() else {
            return;
        };
        let editor = cx.new(|cx| {
            EditorState::new(window, cx)
                .soft_wrap(true)
                .placeholder(if format == Format::Curl {
                    "curl https://api.example.com"
                } else {
                    "Paste source document"
                })
        });
        let state = cx.new(|_| ImportState {
            operation: uuid::Uuid::new_v4(),
            workspace,
            format,
            catalog: None,
            path: path.clone(),
            source: Source {
                files: vec![("Imported request".into(), String::new())],
            },
            editor,
            as_copies: false,
            busy: false,
            submitting: false,
            reload_required: false,
            report: None,
            error: None,
        });
        self.external_import = Some(state.clone());
        if path.is_some() {
            self.load_external_import(&state, cx);
        }
        let owner = cx.entity();
        self.open_deferred_dialog(cx, move |dialog, window, cx| {
            let layout = ui_layout::DialogLayout::new(window.viewport_size(), px(760.));
            let data = state.read(cx);
            let busy = data.busy;
            let reviewed = data.report.is_some();
            let ready = data.report.as_ref().is_some_and(|r| r.preview.is_some() && r.error.is_none());
            let mut content = layout.content().gap_2()
                .child(Label::new("Adds saved inputs only. No requests or scripts run; the active environment is unchanged. Source may contain credentials stored as workspace values.").text_sm().whitespace_normal());
            if busy { content = content.child(if data.submitting { "Committing reviewed import..." } else { "Reading and reviewing..." }); }
            if let Some(error) = &data.error { content = content.child(Label::new(error.clone()).text_color(cx.theme().danger).whitespace_normal()); }
            if let Some(report) = &data.report {
                let mut details = layout.content().gap_2();
                if let Some(preview) = &report.preview {
                    details = details.child(Label::new(format!("{} collections | {} requests | {} environments", preview.collections, preview.requests, preview.environments)).font_semibold())
                        .child(Label::new("Destination: new top-level saved items in the current workspace. Existing items are not overwritten.").text_sm().whitespace_normal());
                    for change in &preview.changes { details = details.child(Label::new(change.clone()).text_sm().whitespace_normal()); }
                }
                if let Some(error) = &report.error { details = details.child(Label::new(error.clone()).text_color(cx.theme().danger).whitespace_normal()); }
                for diagnostic in &report.diagnostics {
                    details = details.child(Label::new(format!("{} {}: {}", if diagnostic.severity == Severity::Error { "Blocked" } else { "Warning" }, diagnostic.path, diagnostic.message)).text_sm().whitespace_normal()
                        .text_color(if diagnostic.severity == Severity::Error { cx.theme().danger } else { cx.theme().muted_foreground }));
                }
                if report.diagnostics.is_empty() && ready { details = details.child(tr("No conversion warnings for this input.")); }
                let rows = report.diagnostics.len()
                    + report.preview.as_ref().map_or(0, |p| p.changes.len() + 2)
                    + usize::from(report.error.is_some());
                let height = px((rows as f32 * 44. + 32.).clamp(100., 260.));
                content = content.child(layout.scrolling_form(height).child(details));
            } else {
                if data.catalog.is_some() {
                    content = content.child(catalog::render(&state, &owner, layout, cx));
                } else if data.source.files.len() == 1 {
                    content = content.child(layout.pane(px(220.)).child(Editor::new(&data.editor).h_full().disabled(busy)));
                } else {
                    content = content.child(Label::new(format!("{} cURL files retained in memory. Edit files externally, then Reload source to review changes. No partial folder import is allowed.", data.source.files.len())).whitespace_normal());
                }
                let choice = state.clone();
                content = content.child(Checkbox::new("external-import-copies").label(tr("Import as copies when names already exist")).checked(data.as_copies).disabled(busy || data.reload_required)
                    .on_click(move |checked, _, cx| choice.update(cx, |s, cx| { s.as_copies = *checked; cx.notify(); })));
            }
            let cancel_owner = owner.clone(); let cancel_state = state.clone();
            let close_owner = owner.clone(); let close_state = state.clone();
            let action_owner = owner.clone(); let action_state = state.clone();
            let back_owner = owner.clone(); let back_state = state.clone();
            let reload_owner = owner.clone(); let reload_state = state.clone();
            let mut footer = h_flex().gap_2().justify_end().flex_wrap();
            if data.catalog.is_some() && !reviewed {
                let edit_state = state.clone(); let edit_owner = owner.clone();
                footer = footer.child(Button::new("import-entry-edit-source").label(tr("Edit source")).disabled(busy || data.reload_required).on_click(move |_, _, cx| {
                    edit_state.update(cx, |s, cx| { s.catalog = None; s.error = None; cx.notify(); });
                    edit_owner.update(cx, |_, cx| cx.notify());
                }));
            }
            if data.path.is_some() && !reviewed {
                footer = footer.child(Button::new("external-import-reload").label(tr("Reload source")).disabled(busy || data.reload_required).on_click(move |_, _, cx| reload_owner.update(cx, |this, cx| this.load_external_import(&reload_state, cx))));
            }
            if reviewed {
                footer = footer.child(Button::new("external-import-back").label(if data.catalog.is_some() { "Back to selection" } else { "Back to source" }).disabled(busy || data.reload_required).on_click(move |_, window, cx| {
                    back_owner.update(cx, |this, cx| { let _ = this.tx.send(GuiIntent::ExternalImport(Command::Cancel { operation: back_state.read(cx).operation })); });
                    back_state.update(cx, |s, cx| { s.report = None; s.error = None; if let Some(explorer) = &s.catalog { explorer.query.read(cx).focus_handle(cx).focus(window, cx); } else { s.editor.read(cx).focus_handle(cx).focus(window, cx); } cx.notify(); });
                }));
            }
            footer = footer.child(Button::new("external-import-cancel").label(tr("Cancel")).disabled(busy).on_click(move |_, window, cx| {
                cancel_owner.update(cx, |this, cx| this.cancel_external_import(&cancel_state, cx)); window.close_dialog(cx);
            })).child(Button::new("external-import-submit").primary().label(if reviewed { "Import atomically" } else if matches!(data.format, Format::OpenApi | Format::Har) && data.catalog.is_none() { "Browse entries" } else if data.catalog.is_some() { "Review selection" } else { "Review import" })
                .disabled(busy || data.reload_required || (reviewed && !ready) || data.catalog.as_ref().is_some_and(|explorer| explorer.selected.is_empty()))
                .on_click(move |_, _, cx| action_owner.update(cx, |this, cx| this.submit_external_import(&action_state, reviewed, cx))));
            layout.frame(dialog).title(format!("Import {}", data.format.label())).close_button(!busy).keyboard(!busy).overlay_closable(!busy)
                .child(layout.scrolling_form(px(440.)).child(content)).footer(gpui_kit::component::dialog::DialogFooter::new().child(footer))
                .on_close(move |_, _, cx| close_owner.update(cx, |this, cx| this.cancel_external_import(&close_state, cx)))
        });
    }

    fn send_external_import(
        &mut self,
        state: &Entity<ImportState>,
        command: Command,
        cx: &mut Context<Self>,
    ) -> bool {
        let error = if self.command_admission_blocked
            || self.workspaces.frozen
            || self.workspaces.recovery
            || self.workspaces.identity().as_ref() != Some(&state.read(cx).workspace)
        {
            Some("Resolve workspace changes, then reopen Import".to_owned())
        } else {
            self.tx
                .send(GuiIntent::ExternalImport(command))
                .err()
                .map(|e| e.message().to_owned())
        };
        if let Some(error) = error {
            state.update(cx, |s, cx| {
                s.error = Some(error);
                cx.notify();
            });
            false
        } else {
            true
        }
    }

    fn load_external_import(&mut self, state: &Entity<ImportState>, cx: &mut Context<Self>) {
        let data = state.read(cx);
        if data.busy || data.reload_required {
            return;
        }
        let Some(path) = data.path.clone() else {
            return;
        };
        let operation = uuid::Uuid::new_v4();
        let command = Command::Load {
            operation,
            workspace: data.workspace.0,
            path,
            format: data.format,
        };
        if self.send_external_import(state, command, cx) {
            state.update(cx, |s, cx| {
                s.operation = operation;
                s.busy = true;
                s.report = None;
                s.catalog = None;
                s.error = None;
                cx.notify();
            });
        }
    }

    fn submit_external_import(
        &mut self,
        state: &Entity<ImportState>,
        apply: bool,
        cx: &mut Context<Self>,
    ) {
        let data = state.read(cx);
        if data.busy || data.reload_required {
            return;
        }
        if !apply && matches!(data.format, Format::OpenApi | Format::Har) && data.catalog.is_none() {
            self.explore_import_catalog(state, cx);
            return;
        }
        let operation = if apply {
            data.operation
        } else {
            uuid::Uuid::new_v4()
        };
        let command = if apply {
            if data
                .report
                .as_ref()
                .is_none_or(|r| r.preview.is_none() || r.error.is_some())
            {
                return;
            }
            Command::Apply {
                operation,
                workspace: data.workspace.0,
            }
        } else {
            let mut source = data.source.clone();
            if source.files.len() == 1 {
                source.files[0].1 = data.editor.read(cx).value().to_string();
            }
            Command::Preview {
                operation,
                workspace: data.workspace.0,
                source,
                format: data.format,
                as_copies: data.as_copies,
                selection: data.catalog.as_ref().map(|explorer| EntrySelection { catalog: explorer.catalog.clone(), selected: explorer.selected.iter().copied().collect() }),
            }
        };
        if self.send_external_import(state, command, cx) {
            state.update(cx, |s, cx| {
                s.operation = operation;
                s.busy = true;
                s.submitting = apply;
                s.error = None;
                cx.notify();
            });
        }
    }

    fn cancel_external_import(&mut self, state: &Entity<ImportState>, cx: &mut Context<Self>) {
        if state.read(cx).busy {
            return;
        }
        let _ = self.tx.send(GuiIntent::ExternalImport(Command::Cancel {
            operation: state.read(cx).operation,
        }));
        if self.external_import.as_ref() == Some(state) {
            self.external_import = None;
        }
    }

    pub(super) fn apply_external_import_update(&mut self, update: Update, cx: &mut Context<Self>) {
        let operation = match &update {
            Update::Explored { operation, .. }
            | Update::Inspected { operation, .. }
            | Update::Loaded { operation, .. }
            | Update::Reviewed { operation, .. }
            | Update::Applied { operation, .. } => *operation,
        };
        let Some(state) = self
            .external_import
            .clone()
            .filter(|s| s.read(cx).operation == operation && self.workspaces.identity().as_ref() == Some(&s.read(cx).workspace))
        else {
            return;
        };
        match update {
            Update::Explored { result, .. } => self.apply_import_catalog(&state, result, cx),
            Update::Inspected { index, result, .. } => state.update(cx, |s, cx| {
                s.busy = false;
                match result {
                    Ok(inspection) => if let Some(explorer) = &mut s.catalog { explorer.inspection = Some((index, inspection)); },
                    Err(error) => s.error = Some(error),
                }
                cx.notify();
            }),
            Update::Loaded { result, .. } => match result {
                Ok(source) => command_admission::defer_window_operation(
                    self.window_handle,
                    cx,
                    move |window, cx| {
                        state.update(cx, |s, cx| {
                            if source.files.len() == 1 {
                                s.editor.update(cx, |editor, cx| {
                                    editor.set_value(source.files[0].1.clone(), window, cx)
                                });
                            }
                            s.source = source;
                            s.busy = false;
                            cx.notify();
                        });
                    },
                ),
                Err(error) => state.update(cx, |s, cx| {
                    s.busy = false;
                    s.error = Some(error);
                    cx.notify();
                }),
            },
            Update::Reviewed { report, .. } => state.update(cx, |s, cx| {
                s.busy = false;
                s.report = Some(report);
                cx.notify();
            }),
            Update::Applied { result, .. } => match result {
                Ok(message) => {
                    state.update(cx, |s, _| {
                        s.busy = false;
                        s.submitting = false;
                    });
                    self.external_import = None;
                    self.set_local_toast_message(message, cx);
                    command_admission::defer_window_operation(
                        self.window_handle,
                        cx,
                        |window, cx| window.close_dialog(cx),
                    );
                }
                Err(error) => state.update(cx, |s, cx| {
                    s.busy = false;
                    s.submitting = false;
                    s.report = None;
                    s.error = Some(error.message);
                    s.reload_required = error.reload_required;
                    cx.notify();
                }),
            },
        }
        cx.notify();
    }
}
