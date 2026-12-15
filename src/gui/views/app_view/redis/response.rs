use super::*;
use gpui_kit::component::{label::Label, list::ListItem, text::TextView};

pub(super) fn bytes_preview(bytes: &[u8]) -> String {
    let preview = &bytes[..bytes.len().min(4096)];
    let text =
        std::str::from_utf8(preview).unwrap_or("Not UTF-8; inspect Hex or export the exact bytes");
    format!(
        "{} bytes (preview up to 4096 bytes)\n\nText\n{}\n\nHex\n{}",
        bytes.len(),
        text,
        SocketEncoding::Hex.display(preview)
    )
}

fn value_preview(value: &RedisValue) -> String {
    match value {
        RedisValue::Nil => "Nil - the selected key does not exist".into(),
        RedisValue::Integer(value) => format!("Integer\n{value}"),
        RedisValue::Simple(value) => format!("Simple string\n{value}"),
        RedisValue::Bytes(value) => bytes_preview(value),
        RedisValue::Array(values) => format!("Array with {} values", values.len()),
    }
}

impl RedisWorkspace {
    fn use_key(&mut self, key: Vec<u8>, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving || self.creating || self.command_pending {
            return;
        }
        if key.len() > rustman_application::protocol::redis::MAX_REDIS_KEY {
            self.status = "This key exceeds the supported 1024-byte read limit".into();
            cx.notify();
            return;
        }
        let (encoding, text) = match String::from_utf8(key.clone()) {
            Ok(text) if !text.chars().any(char::is_control) => (SocketEncoding::Text, text),
            _ => (SocketEncoding::Hex, SocketEncoding::Hex.display(&key)),
        };
        self.key_encoding = encoding;
        self.key
            .update(cx, |state, cx| state.set_value(text, window, cx));
        self.key_select.update(cx, |state, cx| {
            state.set_selected_value(
                &if encoding == SocketEncoding::Hex {
                    "Hex"
                } else {
                    "Text"
                },
                window,
                cx,
            )
        });
        self.operation = RedisOperation::Get;
        self.operation_select
            .update(cx, |state, cx| state.set_selected_value(&"GET", window, cx));
        self.status = "Key selected - Execute sends GET; no read was sent automatically".into();
        cx.notify();
    }

    pub(super) fn render_response(&self, cx: &Context<Self>) -> impl IntoElement {
        let can_next = self.connected()
            && !self.command_pending
            && !self.closing
            && !self.saving
            && !self.creating
            && self
                .response
                .as_ref()
                .and_then(|r| r.next.as_ref())
                .is_some_and(|next| {
                    self.prepared(cx)
                        .is_ok_and(|request| next.matches(&request))
                });
        let export = self.response.as_ref().and_then(|r| match &r.reply {
            RedisReply::Value(RedisValue::Bytes(bytes)) => Some(bytes.clone()),
            _ => None,
        });
        let body=match self.response.as_ref().map(|r|&r.reply) {
            None=>centered_content("redis-no-response",v_flex().items_center().gap(WORKSPACE_GAP)
                .child(Icon::new(IconName::Inbox).size(px(32.))).child(tr("No Redis reply"))
                .child(tr("Connect, choose a read operation and Execute."))).into_any_element(),
            Some(RedisReply::ScanPage {cursor,keys})=>v_flex().flex_1().min_h_0().min_w_0().gap(WORKSPACE_GAP)
                .child(div().flex_shrink_0().text_sm().child(format!("{} keys on this page; cursor {cursor}. COUNT is a hint. SCAN may return duplicates or empty non-final pages.",keys.len())))
                .child(v_flex().flex_1().min_h_0().overflow_y_scrollbar()
                    .children(keys.iter().enumerate().map(|(index,key)| {
                        let value=key.clone();let text=std::str::from_utf8(key).ok().filter(|s|!s.chars().any(char::is_control))
                            .map(|s|if s.is_empty(){"(empty key)".into()}else{s.chars().take(180).collect()})
                            .unwrap_or_else(||format!("Hex: {}",SocketEncoding::Hex.display(&key[..key.len().min(80)])));
                        ListItem::new(("redis-scan-key",index)).flex_shrink_0().child(h_flex().w_full().min_w_0().items_center().gap(WORKSPACE_GAP)
                            .child(Label::new(text).truncate().flex_1()).child(Label::new(format!("{} B",key.len())).text_xs())
                            .child(Button::new(("redis-use-key",index)).small().label(tr("Use key")).disabled(self.saving||self.creating||self.command_pending)
                                .on_click(cx.listener(move |this,_,window,cx|this.use_key(value.clone(),window,cx)))))
                    }))).into_any_element(),
            Some(reply)=>{
                let preview=match reply {RedisReply::Value(value)=>value_preview(value),RedisReply::ServerError{code,detail}=>format!("Server error: {code}\n{detail}"),_=>unreachable!()};
                TextView::markdown(format!("redis-response-{}",self.revision),markdown_code_block("text",&preview)).scrollable(true).selectable(true).size_full().min_h_0().into_any_element()
            }
        };
        v_flex()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .overflow_hidden()
            .gap(WORKSPACE_GAP)
            .child(
                h_flex()
                    .items_center()
                    .gap(WORKSPACE_GAP)
                    .flex_shrink_0()
                    .child(
                        div()
                            .flex_1()
                            .child(self.response.as_ref().map_or("Reply", |reply| {
                                match &reply.command {
                                    RedisRead::Ping => "Last reply - PING",
                                    RedisRead::Get { .. } => "Last reply - GET",
                                    RedisRead::Type { .. } => "Last reply - TYPE",
                                    RedisRead::Strlen { .. } => "Last reply - STRLEN",
                                    RedisRead::Ttl { .. } => "Last reply - TTL",
                                    RedisRead::Scan { .. } => "Last reply - SCAN",
                                }
                            })),
                    )
                    .child(
                        Button::new("redis-next")
                            .small()
                            .label(tr("Next page"))
                            .disabled(!can_next)
                            .on_click(cx.listener(|this, _, _, cx| this.execute(true, cx))),
                    )
                    .child(
                        Button::new("redis-export")
                            .small()
                            .label(tr("Export value"))
                            .disabled(export.is_none())
                            .on_click(cx.listener(move |_, _, _, cx| {
                                if let Some(bytes) = &export {
                                    cx.emit(ValueExport(bytes.clone()));
                                }
                            })),
                    )
                    .child(
                        Button::new("redis-clear")
                            .small()
                            .label(tr("Clear reply"))
                            .disabled(self.response.is_none() || self.command_pending)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.response = None;
                                cx.notify();
                            })),
                    ),
            )
            .child(body)
    }
}
