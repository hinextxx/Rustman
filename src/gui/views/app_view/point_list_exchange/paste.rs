use super::*;
use rustman_iot_application::point_exchange::append_client_points;

impl RustmanAppView {
    pub(in crate::gui::views::app_view) fn paste_client_points(&mut self, cx: &mut Context<Self>) {
        if self.industrial.points.read(cx).has_unapplied_edits(cx) {
            self.set_local_error_message(
                "Apply the point editor and Save list edits before pasting",
                cx,
            );
            return;
        }
        let scope = match self.client_point_import_scope(cx) {
            Ok(scope) if scope.points.selected.is_some() => scope,
            Ok(_) => {
                self.set_local_error_message("Select a point list first", cx);
                return;
            }
            Err(error) => {
                self.set_local_error_message(error, cx);
                return;
            }
        };
        self.open_definition_paste(
            "Paste point definitions",
            "Required: name, target, data_type. Optional: enabled, count, unit, address_base, byte_swap, word_order, scale, offset. Defaults: disabled, count/unit 1, zero-based, big word order, scale 1, offset 0. Up to 128 total points and 2 MiB. No runtime values.",
            "name\ttarget\tdata_type\nPump\tholding:100\tuint16",
            move |this, text, delimiter, cx| {
                this.check_client_point_import_scope(&scope, cx)?;
                let points = client_exchange::paste::decode(text, delimiter)?;
                let list = &scope.points.drafts[scope.points.selected.ok_or("Select a list first")?];
                let lists = append_client_points(&scope.points.drafts, &list.id, &scope.points.protocol,
                    &points, || uuid::Uuid::new_v4().to_string())?;
                this.review_client_point_paste(scope.clone(), lists, cx);
                Ok(())
            }, cx,
        );
    }

    fn review_client_point_paste(
        &self,
        scope: ImportScope,
        lists: Vec<rustman_iot_application::PointList>,
        cx: &mut Context<Self>,
    ) {
        let index = scope
            .points
            .selected
            .expect("paste requires a selected list");
        let added = &lists[index].points[scope.points.drafts[index].points.len()..];
        let preview = format!(
            "Append {} definitions to {} ({} total).\n\n{}\n\nNo existing point is replaced. No connection, polling or write starts. Save explicitly to persist.",
            added.len(),
            definition_exchange::preview_text(&lists[index].name),
            lists[index].points.len(),
            added
                .iter()
                .take(8)
                .map(|p| format!(
                    "- {}: {} / {} / unit {} / count {} / {}",
                    definition_exchange::preview_text(&p.name),
                    definition_exchange::preview_text(&p.target),
                    definition_exchange::preview_text(&p.data_type),
                    p.unit,
                    p.count,
                    if p.enabled { "enabled" } else { "disabled" }
                ))
                .collect::<Vec<_>>()
                .join("\n")
        );
        let parent = cx.entity();
        self.open_deferred_confirmation(cx, move |dialog, window, _| {
            let layout = ui_layout::DialogLayout::new(window.viewport_size(), px(620.));
            let parent = parent.clone();
            let scope = scope.clone();
            let lists = lists.clone();
            layout
                .frame(dialog)
                .title(tr("Review pasted definitions"))
                .child(
                    layout
                        .scrolling_form(px(280.))
                        .child(Label::new(preview.clone()).whitespace_normal()),
                )
                .confirm()
                .button_props(
                    DialogButtonProps::default()
                        .show_cancel(true)
                        .ok_text(tr("Append rows")),
                )
                .on_ok(move |_, window, cx| {
                    parent.update(cx, |this, cx| {
                        let result =
                            this.check_client_point_import_scope(&scope, cx)
                                .and_then(|()| {
                                    let mut session = this.gui_session_data(cx);
                                    session.workspace.industrial_point_lists = lists.clone();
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
                        if let Err(error) = result {
                            this.set_local_error_message(error, cx);
                            return false;
                        }
                        this.industrial.points.update(cx, |view, cx| {
                            view.replace_pasted_lists(lists.clone(), window, cx)
                        });
                        this.set_local_toast_message(
                            "Definitions appended without device I/O; Save to persist",
                            cx,
                        );
                        true
                    })
                })
        });
    }
}
