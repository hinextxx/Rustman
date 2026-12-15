use super::*;
use std::path::PathBuf;
use super::point_lists::PointExchangeScope;
use crate::gui::industrial::{client_exchange, definition_exchange::{self, PointTableFormat}};
use gpui_kit::component::{dialog::DialogButtonProps, label::Label};
use rustman_iot_application::point_exchange::import_client_point_list;
mod paste;

#[derive(Clone)]
struct ImportScope {
    workspace: Option<(rustman_application::domain::WorkspaceId, PathBuf)>,
    points: PointExchangeScope,
}

impl RustmanAppView {
    pub(super) fn confirm_client_point_delete(&mut self, action: rustman_iot_application::point_management::PointEdit, cx: &mut Context<Self>) {
        use rustman_iot_application::point_management::{PointEdit, edit_points};
        let scope = match self.client_point_import_scope(cx) {
            Ok(scope) => scope,
            Err(error) => { self.set_local_error_message(error, cx); return; }
        };
        let Some(index) = scope.points.selected else { return; };
        let list = &scope.points.drafts[index];
        let selected = match &action {
            PointEdit::Delete(ids) => list.points.iter().filter(|p| ids.contains(&p.id)).collect::<Vec<_>>(),
            PointEdit::DeleteList => list.points.iter().collect(),
            _ => return,
        };
        if let Err(error) = edit_points(&scope.points.drafts, &list.id, &action, String::new) {
            self.set_local_error_message(error, cx); return;
        }
        let preview = format!("Delete {} from {}?\nIncludes any selected points hidden by search.\n\n{}\n\nOnly local definitions change. No remote write is sent. Save explicitly to persist.",
            if matches!(action, PointEdit::DeleteList) { "the entire list".into() } else { format!("{} selected points", selected.len()) },
            definition_exchange::preview_text(&list.name), selected.iter().take(8).map(|p| format!("- {} ({})",
                definition_exchange::preview_text(&p.name), definition_exchange::preview_text(&p.target))).collect::<Vec<_>>().join("\n"));
        let parent = cx.entity();
        self.open_deferred_confirmation(cx, move |dialog, window, _| {
            let layout = ui_layout::DialogLayout::new(window.viewport_size(), px(540.));
            let parent = parent.clone(); let scope = scope.clone(); let action = action.clone();
            layout.frame(dialog).title(tr("Delete client definitions"))
                .child(layout.scrolling_form(px(220.)).child(Label::new(preview.clone()).whitespace_normal()))
                .confirm().button_props(DialogButtonProps::default().show_cancel(true).ok_text(tr("Delete definitions")))
                .on_ok(move |_, window, cx| parent.update(cx, |this, cx| {
                    if let Err(error) = this.check_client_point_import_scope(&scope, cx) {
                        this.set_local_error_message(error, cx); return false;
                    }
                    this.industrial.points.update(cx, |view, cx| view.mutate(action.clone(), Some(window), cx));
                    true
                }))
        });
    }

    fn client_point_import_scope(&self, cx: &App) -> Result<ImportScope, String> {
        if self.workspaces.frozen || self.workspaces.recovery || self.industrial.operation_pending {
            return Err("Finish the active workspace or client operation first".into());
        }
        self.industrial.points.read(cx).authoring_scope(cx)?;
        let workspace = self.workspaces.identity();
        if workspace.is_none() { return Err("Select a workspace first".into()); }
        Ok(ImportScope { workspace, points: self.industrial.points.read(cx).exchange_scope(cx)? })
    }

    fn check_client_point_import_scope(&self, expected: &ImportScope, cx: &App) -> Result<(), String> {
        let current = self.client_point_import_scope(cx)?;
        if current.workspace != expected.workspace || current.points != expected.points {
            return Err("Workspace, client protocol or point definitions changed; reopen the import".into());
        }
        Ok(())
    }

    pub(super) fn export_client_points(&mut self, format: PointTableFormat, cx: &mut Context<Self>) {
        if let Err(error) = self.client_point_import_scope(cx) { self.set_local_error_message(error, cx); return; }
        let result = self.industrial.points.update(cx, |view, cx| view.export_document(cx))
            .and_then(|document| client_exchange::encode(format, &document));
        match result {
            Ok(bytes) => self.prompt_export_point_table_content(format, bytes, "rustman-client-points".into(),
                "Exported client point definitions", cx),
            Err(error) => self.set_local_error_message(error, cx),
        }
    }

    pub(super) fn prompt_import_client_points(&mut self, cx: &mut Context<Self>) {
        if self.industrial.points.read(cx).has_unapplied_edits(cx) {
            self.set_local_error_message("Apply the point editor and Save list edits before importing another list", cx);
            return;
        }
        let scope = match self.client_point_import_scope(cx) {
            Ok(scope) => scope,
            Err(error) => { self.set_local_error_message(error, cx); return; }
        };
        let picker = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false,
            multiple: false, prompt: Some("Import client point list (.csv or .json)".into()) });
        cx.spawn(async move |this, cx| {
            let result = match picker.await {
                Ok(Ok(Some(paths))) => paths.into_iter().next().ok_or("No file selected".to_string()),
                Ok(Ok(None)) => { let _ = this.update(cx, |this, cx| this.set_local_toast_message("Client point import canceled", cx)); return; }
                Ok(Err(error)) => Err(format!("Could not open client point file dialog: {error}")),
                Err(error) => Err(format!("Client point file dialog closed unexpectedly: {error}")),
            };
            let path = match result {
                Ok(path) => path,
                Err(error) => { let _ = this.update(cx, |this, cx| this.set_local_error_message(error, cx)); return; }
            };
            if !this.update(cx, |this, cx| {
                if let Err(error) = this.check_client_point_import_scope(&scope, cx) {
                    this.set_local_error_message(error, cx); false
                } else { true }
            }).unwrap_or(false) { return; }
            let decoded = cx.background_executor().spawn(async move {
                let bytes = definition_exchange::read_bounded(&path)?;
                client_exchange::decode(&path, &bytes)
            }).await;
            let _ = this.update(cx, |this, cx| {
                if let Err(error) = this.check_client_point_import_scope(&scope, cx) { this.set_local_error_message(error, cx); return; }
                let lists = decoded.and_then(|document| import_client_point_list(&scope.points.drafts, &document,
                    &scope.points.protocol, || uuid::Uuid::new_v4().to_string()));
                let lists = match lists {
                    Ok(lists) => lists,
                    Err(error) => { this.set_local_error_message(error, cx); return; }
                };
                let list = lists.last().expect("validated import appends one list");
                let rows = list.points.iter().take(8).map(|p| format!("- {}: {} / {} / unit {} / count {}",
                    definition_exchange::preview_text(&p.name), definition_exchange::preview_text(&p.target),
                    definition_exchange::preview_text(&p.data_type), p.unit, p.count)).collect::<Vec<_>>().join("\n");
                let preview = format!("Import a new {} list: {}\n{} points; interval {} ms\n\n{}\n\nExisting lists are preserved. All local IDs are new. No connection, read, polling or write will start. Save explicitly to persist.",
                    list.protocol, definition_exchange::preview_text(&list.name), list.points.len(), list.interval_ms, rows);
                let parent = cx.entity();
                this.open_deferred_confirmation(cx, move |dialog, window, _| {
                    let layout = ui_layout::DialogLayout::new(window.viewport_size(), px(620.));
                    let scope = scope.clone(); let lists = lists.clone(); let parent = parent.clone();
                    layout.frame(dialog).title(tr("Review client point import"))
                        .child(layout.scrolling_form(px(320.)).child(Label::new(preview.clone()).whitespace_normal()))
                        .confirm().button_props(DialogButtonProps::default().show_cancel(true).ok_text(tr("Import list")).cancel_text(tr("Cancel")))
                        .on_ok(move |_, window, cx| parent.update(cx, |this, cx| {
                            let result = this.check_client_point_import_scope(&scope, cx).and_then(|()| {
                                let mut session = this.gui_session_data(cx);
                                session.workspace.industrial_point_lists = lists.clone();
                                let workspace = scope.workspace.as_ref().ok_or("Workspace is unavailable")?.0;
                                crate::gui::native_session::preflight_session(workspace, &session).map_err(|e| e.to_string())
                            });
                            if let Err(error) = result { this.set_local_error_message(error, cx); return false; }
                            this.industrial.points.update(cx, |view, cx| view.replace_imported_lists(lists.clone(), window, cx));
                            this.set_local_toast_message("Client list imported inactive; Save to persist", cx);
                            true
                        }))
                });
            });
        }).detach();
    }
}
