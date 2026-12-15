use super::*;

impl RustmanAppView {
    pub(in crate::gui::views::app_view) fn paste_industrial_points(&mut self, cx: &mut Context<Self>) {
        if self.service_inspector_dirty(cx) {
            self.set_local_error_message("Apply or discard Advanced edits before pasting", cx); return;
        }
        let scope = self.industrial_point_scope(cx);
        if let Err(error) = self.check_service_point_action_scope(&scope, cx) {
            self.set_local_error_message(error, cx);
            return;
        }
        let mode = self.local_services.active_industrial_kind;
        self.open_definition_paste(
            "Paste service point definitions",
            "Required: device_id, name, target, data_type, initial_value. Optional: enabled, writable (both default false). Static rules only. Up to 256 total points and 2 MiB. Initial values are configuration, not live writes. Runtime values and credentials are rejected.",
            "device_id\tname\ttarget\tdata_type\tinitial_value\n1\tPump\tholding:110\tuint16\t0",
            move |this, text, delimiter, cx| {
                if this.service_inspector_dirty(cx) { return Err("Apply or discard Advanced edits before pasting".into()); }
                this.check_service_point_action_scope(&scope, cx)?;
                let imported = definition_exchange::paste::decode(text, delimiter)?;
                let points = definitions::imported(&scope.profile.points, &imported, mode.key())?;
                this.preflight_industrial_points(&scope, &points, cx)?;
                let mut preview = imported_point_table_preview(mode, &imported);
                for point in imported.iter().take(8) {
                    preview.push_str(&format!("\n{}: initial {} / {} / {}", definition_exchange::preview_text(&point.name), definition_exchange::preview_text(&point.value),
                        if point.enabled { "enabled" } else { "disabled" }, if point.writable { "writable" } else { "read-only" }));
                }
                let warning = definition_exchange::duplicate_target_warning(&scope.profile.points, &imported);
                if !warning.is_empty() {
                    preview.push_str(&format!("\n{warning}"));
                }
                preview.push_str("\n\nNo service starts and no live value changes. Save explicitly to persist.");
                let parent = cx.entity(); let scope = scope.clone();
                this.open_deferred_confirmation(cx, move |dialog, window, _| {
                    let layout = ui_layout::DialogLayout::new(window.viewport_size(), px(620.));
                    let parent = parent.clone(); let scope = scope.clone(); let points = points.clone();
                    layout.frame(dialog).title(tr("Review service definitions"))
                        .child(layout.scrolling_form(px(300.)).child(Label::new(preview.clone()).whitespace_normal()))
                        .confirm().button_props(DialogButtonProps::default().show_cancel(true).ok_text(tr("Append rows")))
                        .on_ok(move |_, window, cx| parent.update(cx, |this, cx| {
                            if this.service_inspector_dirty(cx) { this.set_local_error_message("Advanced edits changed; reopen Paste", cx); return false; }
                            let result = this.check_service_point_action_scope(&scope, cx)
                                .and_then(|()| this.admit_industrial_points(&scope, points.clone(), cx));
                            if let Err(error) = result { this.set_local_error_message(error, cx); return false; }
                            this.local_services.selected_industrial_point = None;
                            this.local_services.selected_industrial_points.clear();
                            this.clear_industrial_simulator_point_editor(window, cx);
                            this.sync_industrial_simulator_table(cx);
                            this.local_services.industrial_points_table.update(cx, |table, cx| table.clear_selection(cx));
                            this.set_local_toast_message("Service definitions appended inactive; Save to persist", cx);
                            true
                        }))
                });
                Ok(())
            }, cx,
        );
    }
}
