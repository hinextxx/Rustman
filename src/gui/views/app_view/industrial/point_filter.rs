use super::*;
use rustman_iot_application::definitions::projection::{EnabledFilter, Filter};

impl RustmanAppView {
    pub(in crate::gui::views::app_view) fn filter_industrial_points(&mut self, cx: &mut Context<Self>) {
        let filter = Filter {
            query: self.local_services.industrial_point_search.read(cx).value().to_string(),
            enabled: match self.local_services.industrial_point_filter.read(cx).selected_value().copied() {
                Some("Enabled") => EnabledFilter::Enabled,
                Some("Disabled") => EnabledFilter::Disabled,
                _ => EnabledFilter::All,
            },
        };
        self.local_services.industrial_points_table.update(cx, |table, cx| {
            table.delegate_mut().set_filter(filter);
            // Do not reload the focused editor or discard its unapplied text.
            table.clear_selection(cx);
            cx.notify();
        });
        cx.notify();
    }

    pub(in crate::gui::views::app_view) fn set_visible_industrial_points_checked(&mut self, checked: bool, cx: &mut Context<Self>) {
        let visible = self.local_services.industrial_points_table.read(cx).delegate().visible_ids().to_vec();
        for id in visible {
            if checked { self.local_services.selected_industrial_points.insert(id); }
            else { self.local_services.selected_industrial_points.remove(&id); }
        }
        self.sync_industrial_point_selection(cx);
    }

    pub(in crate::gui::views::app_view) fn industrial_hidden_selection(&self, cx: &App) -> usize {
        self.local_services.industrial_points_table.read(cx).delegate().hidden_selected()
    }

    pub(super) fn render_industrial_point_filter(&self, cx: &Context<Self>) -> impl IntoElement {
        let hidden = self.industrial_hidden_selection(cx);
        let table = self.local_services.industrial_points_table.read(cx).delegate();
        let focused_hidden = self.local_services.selected_industrial_point
            .is_some_and(|index| table.source_to_visible(index).is_none());
        let cell_pending = table.editing.is_some();
        let summary = filter_summary(table.visible_ids().len(), hidden, focused_hidden);
        // Bound the Kit Select root, not just its trigger, so the search retains
        // the remaining width. Keep disclosure out of the controls' flex line.
        v_flex().w_full().min_w_0().gap_1().px_2().py_1().flex_shrink_0()
            .child(h_flex().w_full().min_w_0().gap_2()
                .child(div().flex_1().min_w_0().child(Input::new(&self.local_services.industrial_point_search).prefix(Icon::new(IconName::Search).size(px(12.))).cleanable(true).disabled(cell_pending)))
                .child(ui_layout::fixed_form_control(px(135.))
                    .child(Select::new(&self.local_services.industrial_point_filter).w_full().disabled(cell_pending))))
            .child(Label::new(summary).w_full().min_w_0().whitespace_normal().text_xs()
                .text_color(if hidden > 0 { cx.theme().warning } else { cx.theme().muted_foreground }))
    }
}

fn filter_summary(visible: usize, hidden: usize, focused_hidden: bool) -> String {
    let mut summary = tr("{visible} visible / {hidden} hidden selected")
        .replace("{visible}", &visible.to_string())
        .replace("{hidden}", &hidden.to_string());
    if hidden > 0 { summary.push(' '); summary.push_str(tr("Selected actions include hidden rows.")); }
    if focused_hidden { summary.push(' '); summary.push_str(tr("Focused point is filtered out.")); }
    summary
}
