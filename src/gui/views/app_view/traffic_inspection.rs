//! Kit controls shared by stream and event traffic inspectors.
use super::*;
use crate::gui::traffic::TrafficQuery;
use gpui_kit::component::{
    input::{Input, InputEvent},
    select::{Select, SelectEvent},
    Disableable,
};
type InspectAction<T> = Box<dyn Fn(&mut T, &ClickEvent, &mut Window, &mut Context<T>)>;

pub(super) struct TrafficFilter {
    query: Entity<InputState>,
    destination: Entity<InputState>,
    direction: Entity<SelectState<SearchableVec<LocalizedOption>>>,
    display: Entity<SelectState<SearchableVec<LocalizedOption>>>,
    byte_display: bool,
}

impl TrafficFilter {
    pub(super) fn new<T: 'static>(window: &mut Window, cx: &mut Context<T>) -> Self {
        let query =
            cx.new(|cx| InputState::new(window, cx).localized_placeholder("Search text or hex:00 ff", window, cx));
        let destination = cx.new(|cx| InputState::new(window, cx).localized_placeholder("Event / topic", window, cx));
        let direction = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(["All", "Sent", "Received", "System"].map(LocalizedOption).to_vec()),
                Some(IndexPath::default().row(0)),
                window,
                cx,
            )
        });
        let display = cx.new(|cx| SelectState::new(
            SearchableVec::new(["Text", "Hex"].map(LocalizedOption).to_vec()), Some(IndexPath::default().row(0)), window, cx,
        ));
        cx.subscribe(&display, |_, _, _: &SelectEvent<SearchableVec<LocalizedOption>>, cx| cx.notify()).detach();
        for input in [&query, &destination] {
            cx.subscribe(input, |_, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            })
            .detach();
        }
        cx.subscribe(
            &direction,
            |_, _, _: &SelectEvent<SearchableVec<LocalizedOption>>, cx| cx.notify(),
        )
        .detach();
        Self {
            query,
            destination,
            direction,
            display,
            byte_display: false,
        }
    }
    pub(super) fn with_byte_display(mut self, enabled: bool) -> Self {
        self.byte_display = enabled;
        self
    }
    pub(super) fn hex_display(&self, cx: &App) -> bool {
        self.display.read(cx).selected_value().copied() == Some("Hex")
    }
    pub(super) fn query(&self, cx: &App) -> Result<TrafficQuery, String> {
        TrafficQuery::new(
            &self.query.read(cx).value(),
            &self.destination.read(cx).value(),
            self.direction
                .read(cx)
                .selected_value()
                .copied()
                .unwrap_or("All"),
        )
    }
    pub(super) fn toolbar<T: 'static>(
        &self,
        counts: (usize, usize),
        events: bool,
        cx: &Context<T>,
        export: impl Fn(&mut T, &ClickEvent, &mut Window, &mut Context<T>) + 'static,
        inspect: Option<InspectAction<T>>,
    ) -> impl IntoElement {
        v_flex().w_full().min_w_0().flex_shrink_0().gap_1().px(PANEL_PADDING).py_1()
            .child(h_flex().w_full().min_w_0().items_center().gap_2()
                .child(div().flex_1().min_w_0().child(Input::new(&self.query).prefix(Icon::new(IconName::Search)).cleanable(true).with_size(FORM_CONTROL_SIZE).w_full()))
                .when(events, |row| row.child(div().w(px(140.)).min_w(px(90.)).flex_shrink(1.).child(Input::new(&self.destination).cleanable(true).with_size(FORM_CONTROL_SIZE).w_full())))
                .child(div().w(px(112.)).flex_shrink_0().child(Select::new(&self.direction).with_size(FORM_CONTROL_SIZE).w_full()))
                .when(self.byte_display, |row| row.child(div().w(px(84.)).flex_shrink_0().child(Select::new(&self.display).with_size(FORM_CONTROL_SIZE).w_full())))
                .child(div().text_xs().flex_shrink_0().child(format!("{}/{}", counts.0, counts.1)))
                .when_some(inspect, |row, inspect| row.child(Button::new("traffic-freeze").ghost().with_size(FORM_CONTROL_SIZE)
                    .label(tr("Inspect")).accessibility_label(tr("Inspect frozen traffic"))
                    .disabled(counts.0 == 0).tooltip(tr("Freeze retained matches; receiving continues independently"))
                    .on_click(cx.listener(inspect))))
                .child(Button::new("traffic-export").ghost().with_size(FORM_CONTROL_SIZE).icon(IconName::ArrowDown).accessibility_label(tr("Export filtered traffic")).disabled(counts.0 == 0)
                    .tooltip("Export filtered retained entries as JSON. Snapshot is frozen before choosing a file; may contain secrets.").on_click(cx.listener(export))))
            .when_some(self.query(cx).err(), |view, error| view.child(div().text_xs().text_color(cx.theme().danger).child(error)))
    }
}
