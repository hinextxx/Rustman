use super::*;

pub(in crate::gui::views::app_view) const WORKSPACE_GAP: Pixels = px(8.);
pub(in crate::gui::views::app_view) const PANEL_PADDING: Pixels = px(8.);
pub(in crate::gui::views::app_view) const CONTROL_GAP: Pixels = px(8.);
pub(in crate::gui::views::app_view) const LABEL_GAP: Pixels = px(4.);

#[derive(Default)]
pub(in crate::gui::views::app_view) struct Disclosures(std::collections::HashSet<&'static str>);

impl Disclosures {
    pub fn is_open(&self, id: &'static str) -> bool { self.0.contains(id) }
    pub fn toggle(&mut self, id: &'static str) {
        if !self.0.remove(id) { self.0.insert(id); }
    }
}

impl RustmanAppView {
    pub(in crate::gui::views::app_view) fn reference_toggle(&self, id: &'static str, label: &'static str, cx: &Context<Self>) -> Button {
        Button::new(id).small().ghost().icon(IconName::Info).label(tr(label))
            .selected(self.disclosures.is_open(id))
            .on_click(cx.listener(move |this, _, _, cx| { this.disclosures.toggle(id); cx.notify(); }))
    }

    pub(in crate::gui::views::app_view) fn optional_section(&self, id: &'static str, label: &'static str, content: impl IntoElement, cx: &Context<Self>) -> impl IntoElement {
        gpui_kit::component::collapsible::Collapsible::new()
            .open(self.disclosures.is_open(id)).w_full().items_start().gap(WORKSPACE_GAP)
            .child(self.reference_toggle(id, label, cx))
            .content(content)
    }
}

/// Native flex wrapping measures the available pane, not the whole window.
pub(in crate::gui::views::app_view) fn connection_row() -> Div {
    h_flex()
        .w_full()
        .min_w_0()
        .flex_shrink_0()
        .flex_wrap()
        .items_end()
        .gap(CONTROL_GAP)
}

#[track_caller]
pub(in crate::gui::views::app_view) fn labeled_control(
    label: &'static str,
    width: Pixels,
    control: impl IntoElement,
) -> Div {
    v_flex()
        .w(width)
        .min_w_0()
        .flex_shrink_0()
        .gap(LABEL_GAP)
        .child(Label::new(tr(label)).text_xs())
        .child(control)
}
