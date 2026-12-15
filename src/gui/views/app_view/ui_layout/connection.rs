use super::*;

// Retain the conservative base-text budget; Kit 0.7 Medium controls use text_sm.
const ACTION_TEXT_SCALE: f32 = 1.;

/// Stable content budgets: editing a value must not reflow its entire toolbar.
#[derive(Clone, Copy)]
pub(in crate::gui::views::app_view) struct ConnectionWidth {
    sample: &'static str,
    preferred: Pixels,
    accessory: bool,
}

impl ConnectionWidth {
    pub fn text(sample: &'static str, preferred: f32) -> Self {
        Self {
            sample,
            preferred: px(preferred),
            accessory: false,
        }
    }

    pub fn accessory(mut self) -> Self {
        self.accessory = true;
        self
    }

    fn bounds(self, label: Pixels, value: Pixels) -> (Pixels, Pixels) {
        let chrome = px(if self.accessory { 46. } else { 26. });
        let minimum = label.max(value + chrome).ceil();
        (minimum, self.preferred.max(minimum))
    }
}

fn measure(text: &'static str, scale: f32, window: &Window, cx: &App) -> Pixels {
    window
        .text_system()
        .shape_line(
            text.into(),
            cx.theme().font_size * scale,
            &[TextRun {
                len: text.len(),
                font: font(cx.theme().font_family.clone()),
                color: cx.theme().foreground,
                background_color: None,
                underline: None,
                strikethrough: None,
            }],
            None,
        )
        .width()
}

fn field_layout(minimum: Pixels, preferred: Pixels) -> Div {
    // Flex chooses line breaks before shrinking. A preferred-size basis would
    // wrap too early; start at the usable minimum and let native flex grow it.
    v_flex()
        .w(minimum)
        .min_w(minimum)
        .max_w(preferred)
        .flex_basis(minimum)
        .flex_grow(1.)
        .flex_shrink(1.)
        .gap(LABEL_GAP)
}

#[track_caller]
pub(in crate::gui::views::app_view) fn connection_field(
    label: &'static str,
    width: ConnectionWidth,
    control: impl IntoElement,
    window: &Window,
    cx: &App,
) -> Div {
    let label = tr(label);
    let (minimum, preferred) = width.bounds(
        measure(label, 0.75, window, cx),
        measure(width.sample, 0.875, window, cx),
    );
    field_layout(minimum, preferred)
        .child(
            Label::new(label)
                .text_xs()
                .text_color(cx.theme().muted_foreground),
        )
        .child(
            div()
                .w_full()
                .min_w_0()
                .h(FORM_CONTROL_HEIGHT)
                .child(control),
        )
}

pub(in crate::gui::views::app_view) fn connection_action(
    id: impl Into<ElementId>,
    window: &Window,
    cx: &App,
) -> Button {
    stateful_action(id, ["Connect", "Disconnect", "Working..."], window, cx)
}

pub(in crate::gui::views::app_view) fn stateful_action<const N: usize>(
    id: impl Into<ElementId>,
    labels: [&'static str; N],
    window: &Window,
    cx: &App,
) -> Button {
    let width = action_width(labels.map(|label| measure(tr(label), ACTION_TEXT_SCALE, window, cx)));
    form_action(id).w(width)
}

fn action_width<const N: usize>(labels: [Pixels; N]) -> Pixels {
    labels
        .into_iter()
        .map(|width| width + px(26.))
        .fold(PRIMARY_ACTION_MIN_WIDTH, Pixels::max)
        .ceil()
}
