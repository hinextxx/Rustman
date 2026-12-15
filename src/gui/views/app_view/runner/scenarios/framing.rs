//! Explicit application framing; socket read fragments are never message boundaries.
use super::*;
use rustman_application::domain::scenario::ReplyBoundary;

pub(super) struct FramingEditor {
    mode: Entity<SelectState<Vec<&'static str>>>,
    count: Entity<InputState>,
    delimiter: Entity<InputState>,
    budget: Entity<InputState>,
    _subscriptions: Vec<Subscription>,
}
impl FramingEditor {
    pub(super) fn new(
        reply: Option<&ReplyBoundary>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (mode, count, bytes, budget) = match reply {
            Some(ReplyBoundary::Bytes { count }) => (0, *count, vec![10], 65536),
            Some(ReplyBoundary::Delimiter { bytes, max_bytes }) => {
                (1, 4, bytes.clone(), *max_bytes)
            }
            None => (1, 4, vec![10], 65536),
        };
        let mode = cx.new(|cx| {
            SelectState::new(
                vec!["Byte count", "Delimiter"],
                Some(IndexPath::new(mode)),
                window,
                cx,
            )
        });
        let count = cx.new(|cx| InputState::new(window, cx).default_value(count.to_string()));
        let delimiter = cx.new(|cx| {
            InputState::new(window, cx).default_value(
                bytes
                    .iter()
                    .map(|b| format!("{b:02X}"))
                    .collect::<Vec<_>>()
                    .join(" "),
            )
        });
        let budget = cx.new(|cx| InputState::new(window, cx).default_value(budget.to_string()));
        let mut subscriptions = vec![cx
            .subscribe(&mode, |_, _, _: &SelectEvent<Vec<&'static str>>, cx| {
                cx.notify()
            })];
        for field in [&count, &delimiter, &budget] {
            subscriptions.push(cx.subscribe(field, |_, _, _: &InputEvent, cx| cx.notify()));
        }
        Self {
            mode,
            count,
            delimiter,
            budget,
            _subscriptions: subscriptions,
        }
    }
    pub(super) fn current(&self, cx: &App) -> Result<ReplyBoundary, String> {
        let reply = if self.mode.read(cx).selected_value() == Some(&"Byte count") {
            ReplyBoundary::Bytes {
                count: self
                    .count
                    .read(cx)
                    .value()
                    .parse()
                    .map_err(|_| "Reply byte count must be 1-65536")?,
            }
        } else {
            let text = self.delimiter.read(cx).value();
            if text.len() > 64 {
                return Err("Delimiter must contain 1-16 hexadecimal bytes".into());
            }
            let bytes = text
                .split_whitespace()
                .map(|s| {
                    if s.len() != 2 {
                        return Err(
                            "Use two hex digits per byte, separated by spaces (for example 0D 0A)",
                        );
                    }
                    u8::from_str_radix(s, 16)
                        .map_err(|_| "Delimiter contains a non-hexadecimal byte")
                })
                .collect::<Result<Vec<_>, _>>()?;
            ReplyBoundary::Delimiter {
                bytes,
                max_bytes: self
                    .budget
                    .read(cx)
                    .value()
                    .parse()
                    .map_err(|_| "Reply budget must be 1-65536 bytes")?,
            }
        };
        reply.validate()?;
        Ok(reply)
    }
}
impl Render for FramingEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let delimiter = self.mode.read(cx).selected_value() == Some(&"Delimiter");
        v_flex().w_full().gap_1()
            .child(h_flex().items_end().flex_wrap().gap_2()
                .child(v_flex().w(px(145.)).child(Label::new(tr("Reply boundary")).text_xs()).child(Select::new(&self.mode).w_full()))
                .when(!delimiter, |v| v.child(v_flex().w(px(150.)).child(Label::new(tr("Byte count")).text_xs()).child(Input::new(&self.count).w_full())))
                .when(delimiter, |v| v
                    .child(v_flex().flex_1().min_w(px(150.)).child(Label::new(tr("Delimiter (hex bytes)")).text_xs()).child(Input::new(&self.delimiter).w_full()))
                    .child(v_flex().w(px(150.)).child(Label::new(tr("Maximum reply bytes")).text_xs()).child(Input::new(&self.budget).w_full()))))
            .child(Label::new("Inspect the first complete frame, excluding its delimiter. Close after this step; discard trailing bytes.").text_xs().whitespace_normal())
            .when_some(self.current(cx).err(), |v, e| v.child(Label::new(e).text_xs().text_color(cx.theme().danger).whitespace_normal()))
    }
}
