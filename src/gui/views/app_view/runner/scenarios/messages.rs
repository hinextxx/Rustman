//! Ordered, bounded additional gRPC messages; the saved request owns message one.
use super::*;

struct Message {
    editor: Entity<EditorState>,
    _subscription: Subscription,
}
pub(super) struct MessageEditor {
    rows: Vec<Message>,
}
impl MessageEditor {
    pub(super) fn new(messages: &[String], window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut this = Self { rows: vec![] };
        for message in messages {
            this.add(message, window, cx);
        }
        this
    }
    fn add(&mut self, value: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.rows.len() >= 99 {
            return;
        }
        let editor = cx.new(|cx| {
            EditorState::new(window, cx)
                .language("json")
                .default_value(value)
        });
        let subscription = cx.subscribe(&editor, |_, _, _: &InputEvent, cx| cx.notify());
        self.rows.push(Message {
            editor,
            _subscription: subscription,
        });
        cx.notify();
    }
    pub(super) fn current(&self, cx: &App) -> Result<Vec<String>, String> {
        let mut bytes = 0;
        self.rows
            .iter()
            .enumerate()
            .map(|(index, row)| {
                let text = row.editor.read(cx).value().to_string();
                bytes += text.len();
                if bytes > 256 * 1024 {
                    return Err("Additional gRPC messages exceed 256 KiB".into());
                }
                if text.contains("{{") || text.contains("<<") {
                    return Err(format!(
                        "Input message {}: templates belong in the saved initial message",
                        index + 2
                    ));
                }
                serde_json::from_str::<serde_json::Value>(&text)
                    .map_err(|_| format!("Input message {}: invalid JSON", index + 2))?;
                Ok(text)
            })
            .collect()
    }
}
impl Render for MessageEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex().w_full().gap_2()
            .child(h_flex().items_center().gap_2()
                .child(Label::new(tr("Additional input messages")).text_sm().flex_1())
                .child(Button::new("grpc-message-add").small().label(tr("Add message")).icon(IconName::Plus).disabled(self.rows.len() >= 99)
                    .on_click(cx.listener(|this, _, window, cx| this.add("{}", window, cx)))))
            .child(Label::new("The saved request supplies message 1. Up to 99 additional JSON bodies are sent in order, then half-closed. No automatic replay.").text_xs().whitespace_normal())
            .children(self.rows.iter().enumerate().map(|(index, row)| {
                v_flex().w_full().gap_1().child(h_flex().items_center()
                    .child(Label::new(format!("Message {}", index + 2)).text_xs().flex_1())
                    .child(Button::new(("grpc-message-remove", index)).small().ghost().icon(IconName::Delete).accessibility_label(tr("Remove input message"))
                        .on_click(cx.listener(move |this, _, _, cx| { this.rows.remove(index); cx.notify(); }))))
                    .child(div().h(px(110.)).flex_shrink_0().child(Editor::new(&row.editor).size_full()))
            }))
            .when_some(self.current(cx).err(), |v, e| v.child(Label::new(e).text_xs().text_color(cx.theme().danger).whitespace_normal()))
    }
}
