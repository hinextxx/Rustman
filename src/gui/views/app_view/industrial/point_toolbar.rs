use super::*;

impl RustmanAppView {
    pub(super) fn render_industrial_selected_actions(
        &self, running: bool, focused: bool, selected: bool, cx: &Context<Self>,
    ) -> impl IntoElement {
        let owner = cx.entity();
        Button::new("industrial-selected-actions").xsmall().label(tr("Selected actions"))
            .tooltip(format!("{} checked points, including {} hidden by filters", self.local_services.selected_industrial_points.len(), self.industrial_hidden_selection(cx)))
            .icon(IconName::ChevronDown)
            .dropdown_menu_with_anchor(Anchor::TopRight,
                workspace_menu(self.focus_handle.clone(), move |menu, _, _| {
                    let select = owner.clone();
                    let clear = owner.clone();
                    let delete = owner.clone();
                    let bulk = owner.clone();
                    let enable = owner.clone();
                    let disable = owner.clone();
                    let copies = owner.clone();
                    let duplicate = owner.clone();
                    let delete_focused = owner.clone();
                    menu.item(PopupMenuItem::new(tr("Select all definitions")).on_click(move |_, _, cx| {
                        select.update(cx, |this, cx| this.select_all_industrial_points_for_editing(cx));
                    }))
                    .item(PopupMenuItem::new(tr("Clear selection")).disabled(!selected).on_click(move |_, _, cx| {
                        clear.update(cx, |this, cx| this.clear_industrial_simulator_point_selection(cx));
                    }))
                    .separator()
                    .item(PopupMenuItem::new(tr("Edit selected points...")).disabled(running || !selected).on_click(move |_, window, cx| {
                        bulk.update(cx, |this, cx| this.open_industrial_bulk_editor(window, cx));
                    }))
                    .item(PopupMenuItem::new(tr("Enable selected points")).disabled(running || !selected).on_click(move |_, window, cx| {
                        enable.update(cx, |this, cx| this.set_selected_industrial_points_enabled(true, window, cx));
                    }))
                    .item(PopupMenuItem::new(tr("Disable selected points")).disabled(running || !selected).on_click(move |_, window, cx| {
                        disable.update(cx, |this, cx| this.set_selected_industrial_points_enabled(false, window, cx));
                    }))
                    .item(PopupMenuItem::new(tr("Duplicate selected points")).disabled(running || !selected).on_click(move |_, window, cx| {
                        copies.update(cx, |this, cx| this.duplicate_selected_industrial_points(window, cx));
                    }))
                    .item(PopupMenuItem::new(tr("Delete selected points...")).disabled(running || !selected).on_click(move |_, window, cx| {
                        delete.update(cx, |this, cx| this.delete_selected_industrial_simulator_points(window, cx));
                    }))
                    .separator()
                    .item(PopupMenuItem::new(tr("Duplicate focused point")).disabled(running || !focused).on_click(move |_, window, cx| {
                        duplicate.update(cx, |this, cx| this.duplicate_industrial_simulator_point(window, cx));
                    }))
                    .item(PopupMenuItem::new(tr("Delete focused point...")).disabled(running || !focused).on_click(move |_, window, cx| {
                        delete_focused.update(cx, |this, cx| this.delete_industrial_simulator_point(window, cx));
                    }))
                }))
    }
}
