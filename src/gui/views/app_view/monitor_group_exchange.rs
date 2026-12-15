mod paste;
use super::opcua_monitor::MonitorExchangeScope;
use super::*;
use crate::gui::industrial::{
    definition_exchange::{self, PointTableFormat},
    monitor_exchange,
};
use gpui_kit::component::{dialog::DialogButtonProps, label::Label};
use rustman_iot_application::monitor_exchange::import_monitor_group;
use std::path::PathBuf;

#[derive(Clone)]
struct ImportScope {
    workspace: Option<(rustman_application::domain::WorkspaceId, PathBuf)>,
    groups: MonitorExchangeScope,
}

impl RustmanAppView {
    fn monitor_group_import_scope(&self, cx: &App) -> Result<ImportScope, String> {
        if self.workspaces.frozen || self.workspaces.recovery || self.industrial.operation_pending {
            return Err("Finish the active workspace or client operation first".into());
        }
        if self.industrial.mode != IndustrialMode::OpcUa {
            return Err("Select the OPC UA client first".into());
        }
        let workspace = self.workspaces.identity();
        if workspace.is_none() {
            return Err("Select a workspace first".into());
        }
        Ok(ImportScope {
            workspace,
            groups: self.industrial.monitor.read(cx).exchange_scope(cx)?,
        })
    }

    fn check_monitor_group_import_scope(
        &self,
        expected: &ImportScope,
        cx: &App,
    ) -> Result<(), String> {
        let current = self.monitor_group_import_scope(cx)?;
        if current.workspace != expected.workspace || current.groups != expected.groups {
            return Err("Workspace or monitoring definitions changed; reopen the action".into());
        }
        Ok(())
    }

    pub(super) fn confirm_monitor_delete(
        &mut self,
        action: rustman_iot_application::monitor_management::MonitorEdit,
        cx: &mut Context<Self>,
    ) {
        use rustman_iot_application::monitor_management::{self, MonitorEdit};
        let scope = match self.monitor_group_import_scope(cx) {
            Ok(scope) => scope,
            Err(e) => {
                self.set_local_error_message(e, cx);
                return;
            }
        };
        let groups = match monitor_management::apply(&scope.groups.drafts, &action) {
            Ok(groups) => groups,
            Err(e) => {
                self.set_local_error_message(e, cx);
                return;
            }
        };
        let detail = match &action {
            MonitorEdit::Delete(name) => format!(
                "Delete group {} and its local node definitions?",
                definition_exchange::preview_text(name)
            ),
            MonitorEdit::RemoveNodes { group, nodes } => format!(
                "Remove {} nodes from {}? This includes selected nodes hidden by the filter.\n\n{}",
                nodes.len(),
                definition_exchange::preview_text(group),
                nodes
                    .iter()
                    .take(8)
                    .map(|n| definition_exchange::preview_text(n))
                    .collect::<Vec<_>>()
                    .join("\n")
            ),
            _ => return,
        };
        let preview = format!("{detail}\n\nOnly local definitions are removed. Unapplied group settings are discarded. Server nodes and other groups are unchanged. Save explicitly afterward.");
        let parent = cx.entity();
        self.open_deferred_confirmation(cx, move |dialog, window, _| {
            let layout = ui_layout::DialogLayout::new(window.viewport_size(), px(600.));
            let scope = scope.clone();
            let groups = groups.clone();
            let parent = parent.clone();
            layout
                .frame(dialog)
                .title(tr("Remove monitoring definitions"))
                .child(
                    layout
                        .scrolling_form(px(240.))
                        .child(Label::new(preview.clone()).whitespace_normal()),
                )
                .confirm()
                .button_props(
                    DialogButtonProps::default()
                        .show_cancel(true)
                        .ok_text(tr("Remove"))
                        .cancel_text(tr("Cancel")),
                )
                .on_ok(move |_, window, cx| {
                    parent.update(cx, |this, cx| {
                        let result =
                            this.check_monitor_group_import_scope(&scope, cx)
                                .and_then(|()| {
                                    let mut session = this.gui_session_data(cx);
                                    session.workspace.opcua_monitor_groups = groups.clone();
                                    let workspace = scope
                                        .workspace
                                        .as_ref()
                                        .ok_or("Workspace is unavailable")?
                                        .0;
                                    crate::gui::native_session::preflight_session(
                                        workspace, &session,
                                    )
                                    .map_err(|e| e.to_string())
                                });
                        if let Err(e) = result {
                            this.set_local_error_message(e, cx);
                            return false;
                        }
                        this.industrial.monitor.update(cx, |view, cx| {
                            view.replace_managed_groups(groups.clone(), window, cx)
                        });
                        this.set_local_toast_message(
                            "Monitoring definitions removed; Save to persist",
                            cx,
                        );
                        true
                    })
                })
        });
    }

    pub(super) fn export_monitor_group(
        &mut self,
        format: PointTableFormat,
        cx: &mut Context<Self>,
    ) {
        if let Err(error) = self.monitor_group_import_scope(cx) {
            self.set_local_error_message(error, cx);
            return;
        }
        let result = self
            .industrial
            .monitor
            .update(cx, |view, cx| view.export_document(cx))
            .and_then(|document| monitor_exchange::encode(format, &document));
        match result {
            Ok(bytes) => self.prompt_export_point_table_content(
                format,
                bytes,
                "rustman-monitor-group".into(),
                "Exported monitoring group definitions",
                cx,
            ),
            Err(error) => self.set_local_error_message(error, cx),
        }
    }

    pub(super) fn prompt_import_monitor_groups(&mut self, cx: &mut Context<Self>) {
        if let Err(error) = self.monitor_group_import_scope(cx) {
            self.set_local_error_message(error, cx);
            return;
        }
        if let Err(error) = self
            .industrial
            .monitor
            .update(cx, |view, cx| view.prepare_import(cx))
        {
            self.set_local_error_message(error, cx);
            return;
        }
        let scope = match self.monitor_group_import_scope(cx) {
            Ok(scope) => scope,
            Err(error) => {
                self.set_local_error_message(error, cx);
                return;
            }
        };
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Import monitoring group (.csv or .json)".into()),
        });
        cx.spawn(async move |this, cx| {
            let result = match picker.await {
                Ok(Ok(Some(paths))) => paths.into_iter().next().ok_or("No file selected".to_string()),
                Ok(Ok(None)) => { let _ = this.update(cx, |this, cx| this.set_local_toast_message("Monitoring import canceled", cx)); return; }
                Ok(Err(error)) => Err(format!("Could not open monitoring file dialog: {error}")),
                Err(error) => Err(format!("Monitoring file dialog closed unexpectedly: {error}")),
            };
            let path = match result {
                Ok(path) => path,
                Err(error) => { let _ = this.update(cx, |this, cx| this.set_local_error_message(error, cx)); return; }
            };
            if !this.update(cx, |this, cx| {
                if let Err(error) = this.check_monitor_group_import_scope(&scope, cx) {
                    this.set_local_error_message(error, cx); false
                } else { true }
            }).unwrap_or(false) { return; }
            let decoded = cx.background_executor().spawn(async move {
                let bytes = definition_exchange::read_bounded(&path)?;
                monitor_exchange::decode(&path, &bytes)
            }).await;
            let _ = this.update(cx, |this, cx| {
                if let Err(error) = this.check_monitor_group_import_scope(&scope, cx) { this.set_local_error_message(error, cx); return; }
                let groups = match decoded.and_then(|document| import_monitor_group(&scope.groups.drafts, &document)) {
                    Ok(groups) => groups,
                    Err(error) => { this.set_local_error_message(error, cx); return; }
                };
                let group = groups.last().expect("validated import appends one group");
                let config = &group.config;
                let rows = config.nodes.iter().take(8).map(|node| format!("- {} [{}]",
                    definition_exchange::preview_text(node), if group.disabled.contains(node) { "disabled" } else { "enabled" }))
                    .collect::<Vec<_>>().join("\n");
                let preview = format!("Import group: {}\n{} nodes; publishing {} ms; sampling {} ms\nQueue: {}; discard oldest: {}; absolute deadband: {}\n\n{}\n\nExisting groups are preserved. Node IDs belong to the target server. No connection or subscription starts. Save explicitly to persist.",
                    definition_exchange::preview_text(&config.name), config.nodes.len(), config.publishing_ms,
                    config.sampling_ms, config.queue_size, config.discard_oldest,
                    if config.absolute_deadband.is_empty() { "None" } else { &config.absolute_deadband }, rows);
                let parent = cx.entity();
                this.open_deferred_confirmation(cx, move |dialog, window, _| {
                    let layout = ui_layout::DialogLayout::new(window.viewport_size(), px(620.));
                    let scope = scope.clone(); let groups = groups.clone(); let parent = parent.clone();
                    layout.frame(dialog).title(tr("Review monitoring import"))
                        .child(layout.scrolling_form(px(320.)).child(Label::new(preview.clone()).whitespace_normal()))
                        .confirm().button_props(DialogButtonProps::default().show_cancel(true).ok_text(tr("Import group")).cancel_text(tr("Cancel")))
                        .on_ok(move |_, window, cx| parent.update(cx, |this, cx| {
                            let result = this.check_monitor_group_import_scope(&scope, cx).and_then(|()| {
                                let mut session = this.gui_session_data(cx);
                                session.workspace.opcua_monitor_groups = groups.clone();
                                let workspace = scope.workspace.as_ref().ok_or("Workspace is unavailable")?.0;
                                crate::gui::native_session::preflight_session(workspace, &session).map_err(|e| e.to_string())
                            });
                            if let Err(error) = result { this.set_local_error_message(error, cx); return false; }
                            this.industrial.monitor.update(cx, |view, cx| view.replace_imported_groups(groups.clone(), window, cx));
                            this.set_local_toast_message("Monitoring group imported inactive; Save to persist", cx);
                            true
                        }))
                });
            });
        }).detach();
    }
}
