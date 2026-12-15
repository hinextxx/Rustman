mod dialog;
mod density;
mod connection;
pub(super) use connection::{connection_action, connection_field, stateful_action, ConnectionWidth};
pub(super) use density::*;
pub(super) use dialog::DialogLayout;

use super::*;
use gpui_kit::component::list::ListItem;
use gpui_kit::component::menu::PopupMenu;
use gpui_kit::component::{label::Label, Size};
use std::{cell::RefCell, collections::HashMap};

pub(super) const FORM_CONTROL_SIZE: Size = Size::Medium;
pub(super) const FORM_CONTROL_HEIGHT: Pixels = px(32.);
pub(super) const PRIMARY_ACTION_MIN_WIDTH: Pixels = px(88.);
pub(super) const TAB_HEIGHT: Pixels = px(32.);
pub(super) const RAIL_WIDTH: Pixels = px(38.);

impl RustmanAppView {
    pub(super) fn schedule_traffic_redraw(&mut self, cx: &mut Context<Self>) {
        if self.traffic_redraw.is_some() {
            return;
        }
        // Apply every event immediately; only redundant repaint notifications wait.
        // One owned task bounds pending work and is canceled with the view.
        self.traffic_redraw = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(33)).await;
            let _ = this.update(cx, |this, cx| {
                this.traffic_redraw = None;
                cx.notify();
            });
        }));
    }
}

pub(super) fn editor_actions() -> Div {
    h_flex()
        .min_w_0()
        .max_w_full()
        .flex_wrap()
        .items_center()
        .justify_end()
        .gap(LABEL_GAP)
}

/// Status may wrap at narrow widths; it must never shrink under its contents.
pub(super) fn status_strip(cx: &App) -> Div {
    h_flex()
        .w_full()
        .min_w_0()
        .min_h(FORM_CONTROL_HEIGHT)
        .flex_shrink_0()
        .flex_wrap()
        .items_center()
        .gap(CONTROL_GAP)
        .px(PANEL_PADDING)
        .py(LABEL_GAP)
        .text_xs()
        .bg(cx.theme().tab_bar)
        .border_b_1()
        .border_color(cx.theme().border)
}

pub(super) fn notification_anchor() -> Div {
    h_flex()
        .absolute()
        .bottom(px(40.))
        .left_4()
        .right_4()
        .justify_center()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ResponseStatusTone {
    Neutral,
    Information,
    Success,
    Warning,
    Error,
}

fn response_status_tone(code: u16, text: &str) -> ResponseStatusTone {
    if text.to_ascii_lowercase().contains("cancel") {
        return ResponseStatusTone::Neutral;
    }
    match code {
        100..=199 => ResponseStatusTone::Information,
        200..=299 => ResponseStatusTone::Success,
        300..=399 => ResponseStatusTone::Warning,
        _ => ResponseStatusTone::Error,
    }
}

pub(super) fn response_status_color(code: u16, text: &str, cx: &App) -> Hsla {
    match response_status_tone(code, text) {
        ResponseStatusTone::Neutral => cx.theme().muted_foreground,
        ResponseStatusTone::Information => cx.theme().blue,
        ResponseStatusTone::Success => cx.theme().green,
        ResponseStatusTone::Warning => cx.theme().yellow,
        ResponseStatusTone::Error => cx.theme().red,
    }
}

pub(super) fn industrial_log_height(window_height: Pixels) -> Pixels {
    (window_height * 0.25).clamp(px(144.), px(250.))
}

pub(super) fn industrial_monitor_log_height(window_height: Pixels, expanded: bool) -> Pixels {
    if expanded {
        industrial_log_height(window_height).min(px(180.))
    } else {
        px(36.)
    }
}

#[derive(Default)]
pub(super) struct TabScrollState {
    handles: RefCell<HashMap<&'static str, ScrollHandle>>,
    selections: RefCell<HashMap<&'static str, (usize, Pixels, Pixels)>>,
}

impl TabScrollState {
    fn handle(&self, id: &'static str) -> ScrollHandle {
        self.handles.borrow_mut().entry(id).or_default().clone()
    }

    fn selected_handle(&self, id: &'static str, selected_index: usize) -> ScrollHandle {
        let handle = self.handle(id);
        let selection = (selected_index, handle.bounds().size.width, handle.max_offset().x);
        if self.selections.borrow_mut().insert(id, selection) != Some(selection) {
            // Kit keeps manual scrolling independent from selection. Reveal only
            // on activation or geometry changes, including dynamic count labels.
            handle.scroll_to_item(selected_index);
        }
        handle
    }
}

impl RustmanAppView {
    pub(super) fn workspace_tabs(&self, id: &'static str, selected_index: usize) -> TabBar {
        let handle = self.tab_scroll_state.selected_handle(id, selected_index);
        let mut tabs = workspace_tabs(id)
            .track_scroll(&handle)
            .selected_index(selected_index);
        if handle.max_offset().x > px(0.) {
            let arrows = [-1., 1.].into_iter().enumerate().map(|(index, direction)| {
                let handle = handle.clone();
                Button::new((id, index))
                    .ghost()
                    .xsmall()
                    .icon(if direction < 0. {
                        IconName::ChevronLeft
                    } else {
                        IconName::ChevronRight
                    })
                    .accessibility_label(if direction < 0. { "Scroll tabs left" } else { "Scroll tabs right" })
                    .tooltip(if direction < 0. {
                        "Scroll tabs left"
                    } else {
                        "Scroll tabs right"
                    })
                    .on_click(move |_, window, _| {
                        let offset = tab_scroll_offset(
                            handle.offset().x,
                            handle.max_offset().x,
                            direction * px(180.),
                        );
                        handle.set_offset(point(offset, px(0.)));
                        window.refresh();
                    })
            });
            // Native controls drive the TabBar's own viewport, including with a mouse
            // that cannot emit horizontal wheel events. Do not nest a second scroller.
            tabs = tabs.prefix(h_flex().items_center().children(arrows));
        }
        tabs
    }
}

fn tab_scroll_offset(current: Pixels, extent: Pixels, delta: Pixels) -> Pixels {
    (current - delta).clamp(-extent.max(px(0.)), px(0.))
}

pub(super) fn request_settings_height(viewport_height: Pixels) -> Pixels {
    (viewport_height * 0.24).clamp(px(120.), px(200.))
}

pub(super) fn dialog_body_height(viewport_height: Pixels) -> Pixels {
    (viewport_height - px(260.)).clamp(px(0.), px(420.))
}

pub(super) fn workspace_tabs(id: impl Into<ElementId>) -> TabBar {
    // TabBar owns the horizontal scroll viewport; do not nest another scroll container.
    TabBar::new(id)
        .segmented()
        .with_size(Size::Medium)
        .h(TAB_HEIGHT)
        .w_full()
        .min_w_0()
        .flex_shrink_0()
}

pub(super) fn navigation_list_item(
    id: impl Into<ElementId>,
    theme: &gpui_kit::component::Theme,
) -> ListItem {
    ListItem::new(id).rounded(theme.radius)
}

pub(super) fn rail_button(id: &'static str, icon: IconName) -> Button {
    // Button applies its own size to icons, overriding Icon::size.
    Button::new(id)
        .ghost()
        .large()
        .h(px(40.))
        .w(px(32.))
        .px(px(3.))
        .icon(icon)
}

/// Kit Select styles its trigger, but its root still fills its parent.
pub(super) fn fixed_form_control(width: Pixels) -> Div {
    div().w(width).h(FORM_CONTROL_HEIGHT).flex_shrink_0()
}

pub(super) fn form_action(id: impl Into<ElementId>) -> Button {
    Button::new(id)
        .with_size(FORM_CONTROL_SIZE)
        .h(FORM_CONTROL_HEIGHT)
        .min_w(PRIMARY_ACTION_MIN_WIDTH)
        .flex_shrink_0()
}

pub(super) fn connection_fields() -> Div {
    // Native controls own their borders and focus rings; the row only lays them out.
    connection_row().flex_nowrap().flex_1().items_center()
}

pub(super) fn workspace_menu(
    focus: FocusHandle,
    build: impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static,
) -> impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu {
    move |menu, window, cx| build(menu.action_context(focus.clone()), window, cx)
}

pub(super) fn empty_state_viewport() -> Div {
    v_flex().flex_1().size_full().min_w_0().min_h_0()
}

pub(super) fn empty_state_content(cx: &App, title: &str, subtitle: &str) -> Div {
    v_flex()
        .w_full()
        .min_w_0()
        .items_center()
        .justify_center()
        .px_5()
        .gap_3()
        .child(h_flex().w_full().justify_center().child(
            Icon::new(IconName::Inbox).size(px(32.)).flex_shrink_0()
                .text_color(cx.theme().muted_foreground),
        ))
        .child(Label::new(tr(title).to_owned()).w_full().whitespace_normal().text_center()
            .text_sm().font_weight(FontWeight::BOLD))
        .when(!subtitle.is_empty(), |this| this.child(
            Label::new(tr(subtitle).to_owned()).w_full().whitespace_normal().text_center()
                .text_xs().text_color(cx.theme().muted_foreground),
        ))
}

pub(super) fn empty_state_body() -> Div {
    v_flex()
        .w_full()
        .min_w_0()
        .min_h_full()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .py_5()
}

pub(super) fn centered_content(
    id: impl Into<ElementId>,
    content: impl IntoElement,
) -> impl IntoElement {
    fill_scroll_viewport(id, empty_state_body().child(content))
}

#[derive(IntoElement)]
struct FillScrollViewport {
    id: ElementId,
    content: AnyElement,
    handle: Option<ScrollHandle>,
}

pub(super) fn fill_scroll_viewport(
    id: impl Into<ElementId>,
    content: impl IntoElement,
) -> impl IntoElement {
    FillScrollViewport {
        id: id.into(),
        content: content.into_any_element(),
        handle: None,
    }
}

pub(super) fn tracked_scroll_viewport(
    id: impl Into<ElementId>,
    handle: ScrollHandle,
    content: impl IntoElement,
) -> impl IntoElement {
    FillScrollViewport {
        id: id.into(),
        content: content.into_any_element(),
        handle: Some(handle),
    }
}

impl RenderOnce for FillScrollViewport {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let handle = self.handle.unwrap_or_else(|| {
            window
                .use_keyed_state(self.id.clone(), cx, |_, _| ScrollHandle::default())
                .read(cx)
                .clone()
        });
        // Keep the flex viewport intact; Scrollable's wrapper moves its style to an ancestor.
        empty_state_viewport()
            .id(self.id)
            .overflow_y_scroll()
            .track_scroll(&handle)
            .vertical_scrollbar(&handle)
            .child(self.content)
    }
}
