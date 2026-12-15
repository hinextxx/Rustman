use super::*;
use rustman_iot_application::monitor_exchange::append_monitor_nodes;

impl RustmanAppView {
    pub(in crate::gui::views::app_view) fn paste_monitor_nodes(&mut self, cx: &mut Context<Self>) {
        let preparation = self.monitor_group_import_scope(cx).and_then(|_| {
            self.industrial.monitor.update(cx, |view, cx| view.prepare_import(cx))
        }).and_then(|()| self.monitor_group_import_scope(cx));
        let scope = match preparation {
            Ok(scope) if scope.groups.selected.is_some() => scope,
            Ok(_) => { self.set_local_error_message("Select a monitoring group first", cx); return; }
            Err(error) => { self.set_local_error_message(error, cx); return; }
        };
        self.open_definition_paste("Paste monitoring nodes",
            "Required: node_id. Optional: enabled (default false). Up to 64 total nodes and 2 MiB. Group settings remain unchanged. Runtime values, endpoints and credentials are not accepted.",
            "node_id\tenabled\nns=2;s=Temperature\tfalse",
            move |this, text, delimiter, cx| {
                this.check_monitor_group_import_scope(&scope, cx)?;
                let nodes = monitor_exchange::paste::decode(text, delimiter)?;
                let index = scope.groups.selected.ok_or("Select a group first")?;
                let groups = append_monitor_nodes(&scope.groups.drafts, &scope.groups.drafts[index].config.name, &nodes)?;
                super::super::opcua_monitor::validate_node_ids(&groups[index].config.nodes)?;
                let preview = format!("Append {} nodes to {} ({} total).\n\n{}\n\nExisting settings and nodes are preserved. No connection or subscription starts. Save explicitly to persist.",
                    nodes.len(), definition_exchange::preview_text(&groups[index].config.name), groups[index].config.nodes.len(),
                    nodes.iter().take(8).map(|node| format!("- {} [{}]", definition_exchange::preview_text(&node.node_id), if node.enabled { "enabled" } else { "disabled" })).collect::<Vec<_>>().join("\n"));
                let parent = cx.entity(); let scope = scope.clone();
                this.open_deferred_confirmation(cx, move |dialog, window, _| {
                    let layout = ui_layout::DialogLayout::new(window.viewport_size(), px(620.));
                    let parent = parent.clone(); let scope = scope.clone(); let groups = groups.clone();
                    layout.frame(dialog).title(tr("Review monitoring nodes"))
                        .child(layout.scrolling_form(px(280.)).child(Label::new(preview.clone()).whitespace_normal()))
                        .confirm().button_props(DialogButtonProps::default().show_cancel(true).ok_text(tr("Append rows")))
                        .on_ok(move |_, window, cx| parent.update(cx, |this, cx| {
                            let result = this.check_monitor_group_import_scope(&scope, cx).and_then(|()| {
                                let mut session = this.gui_session_data(cx);
                                session.workspace.opcua_monitor_groups = groups.clone();
                                crate::gui::native_session::preflight_session(scope.workspace.as_ref().ok_or("Workspace unavailable")?.0, &session).map_err(|e| e.to_string())
                            });
                            if let Err(error) = result { this.set_local_error_message(error, cx); return false; }
                            this.industrial.monitor.update(cx, |view, cx| view.replace_pasted_groups(groups.clone(), window, cx));
                            this.set_local_toast_message("Monitoring nodes appended inactive; Save to persist", cx);
                            true
                        }))
                });
                Ok(())
            }, cx);
    }
}
