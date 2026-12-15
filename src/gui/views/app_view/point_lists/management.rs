use super::*;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};

impl PointListsView {
    pub(in crate::gui::views::app_view) fn mutate(&mut self, action: PointEdit, window: Option<&mut Window>, cx: &mut Context<Self>) {
        let result = (|| {
            if self.table.read(cx).delegate().editing.is_some() { return Err("Submit or cancel the current cell first".into()); }
            self.exchange_scope(cx)?;
            let list = self.selected.ok_or("Select a point list first")?;
            let mut drafts = self.drafts.clone();
            if !matches!(action, PointEdit::Delete(_) | PointEdit::DeleteList) {
                drafts[list] = self.captured_list(cx)?;
            }
            point_management::edit_points(&drafts, &drafts[list].id, &action,
                || uuid::Uuid::new_v4().to_string())
        })();
        match result {
            Err(error) => self.message = error,
            Ok(lists) => {
                self.stop(cx);
                self.samples.clear();
        self.write_feedback.clear();
                self.trend.clear();
                self.drafts = lists;
                match action {
                    PointEdit::DuplicateList => self.selected = Some(self.drafts.len() - 1),
                    PointEdit::DeleteList => self.selected = self.drafts.iter().position(|l| l.protocol == self.protocol),
                    _ => {}
                }
                self.selected_points.clear();
                if let Some(window) = window { self.load_list_fields(window, cx); }
                self.message = "Definitions changed; Save to persist. Acquisition remains inactive.".into();
            }
        }
        self.refresh(cx);
    }

    pub(super) fn management_toolbar(&self, cx: &Context<Self>) -> impl IntoElement {
        let cell_pending = self.table.read(cx).delegate().editing.is_some();
        let busy = self.running || self.writing || self.editor || self.preview.is_some() || self.table.read(cx).delegate().editing.is_some();
        let visible: BTreeSet<String> = self.table.read(cx).delegate().rows.iter().map(|r| r.point.id.clone()).collect();
        let hidden = self.selected_points.difference(&visible).count();
        let all = !visible.is_empty() && visible.is_subset(&self.selected_points);
        let owner = cx.entity();
        let selected = !self.selected_points.is_empty();
        let can_copy_list = !busy && self.selected.is_some()
            && self.drafts.len() < rustman_iot_application::MAX_POINT_LISTS;
        h_flex().w_full().min_w_0().gap_2().flex_wrap().items_center()
            .child(div().flex_1().min_w(px(180.)).child(Input::new(&self.search).disabled(cell_pending).small().prefix(IconName::Search).cleanable(true)))
            .child(Checkbox::new("client-select-visible").label(tr("Select visible")).checked(all)
                .disabled(cell_pending || visible.is_empty()).on_click(cx.listener(move |this, checked, _, cx| {
                    if *checked { this.selected_points.extend(visible.iter().cloned()); }
                    else { this.selected_points.retain(|id| !visible.contains(id)); }
                    this.refresh(cx);
                })))
            .child(format!("{} selected ({hidden} hidden)", self.selected_points.len()))
            .child(Button::new("client-point-actions").small().label(tr("Actions"))
                .icon(IconName::ChevronDown)
                .tooltip("Manage selected definitions or duplicate this list; no device writes")
                .dropdown_menu_with_anchor(Anchor::TopRight, workspace_menu(
                    self.table.read(cx).focus_handle(cx), move |mut menu, _, _| {
                        for (label, enabled) in [("Enable selected", true), ("Disable selected", false)] {
                            let owner = owner.clone();
                            menu = menu.item(PopupMenuItem::new(label).disabled(busy || !selected)
                                .on_click(move |_, _, cx| owner.update(cx, |this, cx| {
                                    this.mutate(PointEdit::Enabled(this.selected_points.clone(), enabled), None, cx);
                                })));
                        }
                        let copy = owner.clone();
                        let delete = owner.clone();
                        let list = owner.clone();
                        menu.item(PopupMenuItem::new(tr("Copy selected points")).disabled(busy || !selected)
                            .on_click(move |_, _, cx| copy.update(cx, |this, cx| {
                                this.mutate(PointEdit::Duplicate(this.selected_points.clone()), None, cx);
                            })))
                            .item(PopupMenuItem::new(tr("Delete selected points...")).disabled(busy || !selected)
                                .on_click(move |_, _, cx| delete.update(cx, |this, cx| {
                                    cx.emit(PointListEvent::Delete(PointEdit::Delete(this.selected_points.clone())));
                                })))
                            .separator()
                            .item(PopupMenuItem::new(tr("Copy list")).disabled(!can_copy_list)
                                .on_click(move |_, window, cx| list.update(cx, |this, cx| {
                                    this.mutate(PointEdit::DuplicateList, Some(window), cx);
                                })))
                    })))
            .child(Button::new("point-editor-toggle").xsmall().ghost()
                .label(if self.editor { "Hide advanced editor" } else { "Advanced editor" })
                .disabled(self.running || self.writing || cell_pending || self.selected.is_none())
                .on_click(cx.listener(|this, _, window, cx| {
                    if this.editor { cx.emit(PointListEvent::Navigate(PointNavigation::CloseEditor)); }
                    else { this.edit(None, window, cx); }
                })))
    }
}
