use super::*;

impl WritePanel {
    pub(in crate::gui::views::app_view::redis) fn new(
        window: &mut Window,
        cx: &mut Context<RedisWorkspace>,
    ) -> Self {
        let panel = Self {
            saved: false,
            key: RedisWorkspace::input("", "Key (empty key is valid)", window, cx),
            key_encoding: SocketEncoding::Text,
            key_select: RedisWorkspace::select(vec!["Text", "Hex"], window, cx),
            value: cx.new(|cx| {
                EditorState::new(window, cx).localized_placeholder("Value - up to 64 KiB including key bytes", window, cx)
            }),
            value_encoding: PayloadEncoding::Text,
            value_select: RedisWorkspace::select(vec!["Text", "JSON", "Hex"], window, cx),
            condition: RedisWriteCondition::IfAbsent,
            condition_select: RedisWorkspace::select(
                vec![
                    "Create only (NX)",
                    "Replace existing (XX)",
                    "Create or replace",
                ],
                window,
                cx,
            ),
            expiry: RedisWriteExpiry::Keep,
            expiry_select: RedisWorkspace::select(
                vec!["Keep existing TTL", "Remove expiry", "Expire after (ms)"],
                window,
                cx,
            ),
            expiry_ms: RedisWorkspace::input("60000", "Expiry ms", window, cx),
            reviewing: false,
            stop: None,
            generation: uuid::Uuid::new_v4(),
            job: None,
            status: "Review SET before sending. Save never writes a key.".into(),
            scope: None,
        };
        cx.observe(&panel.value, |_, _, cx| cx.notify()).detach();
        cx.subscribe(
            &panel.condition_select,
            |this, _, event: &SelectEvent<SearchableVec<&'static str>>, cx| {
                if let SelectEvent::Confirm(Some(value)) = event {
                    this.write.condition = match *value {
                        "Replace existing (XX)" => RedisWriteCondition::IfPresent,
                        "Create or replace" => RedisWriteCondition::Always,
                        _ => RedisWriteCondition::IfAbsent,
                    };
                    cx.notify();
                }
            },
        )
        .detach();
        cx.subscribe(
            &panel.expiry_select,
            |this, _, event: &SelectEvent<SearchableVec<&'static str>>, cx| {
                if let SelectEvent::Confirm(Some(value)) = event {
                    this.write.expiry = match *value {
                        "Remove expiry" => RedisWriteExpiry::Persistent,
                        "Expire after (ms)" => RedisWriteExpiry::AfterMillis,
                        _ => RedisWriteExpiry::Keep,
                    };
                    cx.notify();
                }
            },
        )
        .detach();
        cx.subscribe_in(
            &panel.key_select,
            window,
            |this, _, event: &SelectEvent<SearchableVec<&'static str>>, window, cx| {
                let SelectEvent::Confirm(Some(label)) = event else {
                    return;
                };
                let next = if *label == "Hex" {
                    SocketEncoding::Hex
                } else {
                    SocketEncoding::Text
                };
                let panel = &mut this.write;
                if next == panel.key_encoding {
                    return;
                }
                let converted = panel
                    .key_encoding
                    .decode(&panel.key.read(cx).value())
                    .map_err(|e| e.to_string())
                    .and_then(|bytes| {
                        if next == SocketEncoding::Hex {
                            Ok(next.display(&bytes))
                        } else {
                            String::from_utf8(bytes)
                                .map_err(|_| "Binary key requires Hex encoding".into())
                        }
                    });
                match converted {
                    Ok(value) => {
                        panel.key_encoding = next;
                        panel
                            .key
                            .update(cx, |state, cx| state.set_value(value, window, cx));
                    }
                    Err(error) => {
                        panel.status = error;
                        panel.key_select.update(cx, |state, cx| {
                            state.set_selected_value(
                                &if panel.key_encoding == SocketEncoding::Hex {
                                    "Hex"
                                } else {
                                    "Text"
                                },
                                window,
                                cx,
                            )
                        });
                    }
                }
                cx.notify();
            },
        )
        .detach();
        cx.subscribe_in(
            &panel.value_select,
            window,
            |this, _, event: &SelectEvent<SearchableVec<&'static str>>, window, cx| {
                let SelectEvent::Confirm(value) = event;
                let Some(next) = value.and_then(PayloadEncoding::from_label) else {
                    return;
                };
                let panel = &mut this.write;
                if next == panel.value_encoding {
                    return;
                }
                let current = panel.value.read(cx).value().to_string();
                let converted = if current.is_empty() {
                    Ok(String::new())
                } else {
                    rustman_application::payloads::prepare(panel.value_encoding, &current)
                        .and_then(|bytes| rustman_application::payloads::file_input(next, bytes))
                };
                match converted {
                    Ok(value) => {
                        panel.value_encoding = next;
                        panel
                            .value
                            .update(cx, |state, cx| state.set_value(value, window, cx));
                    }
                    Err(error) => {
                        panel.status = error;
                        panel.value_select.update(cx, |state, cx| {
                            state.set_selected_value(&panel.value_encoding.label(), window, cx)
                        });
                    }
                }
                cx.notify();
            },
        )
        .detach();
        panel
    }

    pub(in crate::gui::views::app_view::redis) fn capture(
        &self,
        cx: &App,
    ) -> Option<RedisWriteDefinition> {
        let draft = RedisWriteDefinition {
            key: self.key.read(cx).value().to_string(),
            key_encoding: self.key_encoding,
            value: self.value.read(cx).value().to_string(),
            value_encoding: self.value_encoding,
            condition: self.condition,
            expiry: self.expiry,
            expiry_ms: self.expiry_ms.read(cx).value().to_string(),
        };
        (self.saved || draft != RedisWriteDefinition::default()).then_some(draft)
    }

    pub(in crate::gui::views::app_view::redis) fn hydrate(
        &mut self,
        input: Option<RedisWriteDefinition>,
        window: &mut Window,
        cx: &mut Context<RedisWorkspace>,
    ) {
        self.saved = input.is_some();
        let input = input.unwrap_or_default();
        self.key_encoding = input.key_encoding;
        self.value_encoding = input.value_encoding;
        self.condition = input.condition;
        self.expiry = input.expiry;
        self.key
            .update(cx, |state, cx| state.set_value(input.key, window, cx));
        self.value
            .update(cx, |state, cx| state.set_value(input.value, window, cx));
        self.expiry_ms
            .update(cx, |state, cx| state.set_value(input.expiry_ms, window, cx));
        for (select, label) in [
            (
                &self.key_select,
                if self.key_encoding == SocketEncoding::Hex {
                    "Hex"
                } else {
                    "Text"
                },
            ),
            (&self.value_select, self.value_encoding.label()),
            (&self.condition_select, condition_label(self.condition)),
            (&self.expiry_select, expiry_label(self.expiry)),
        ] {
            select.update(cx, |state, cx| state.set_selected_value(&label, window, cx));
        }
        self.generation = uuid::Uuid::new_v4();
        self.reviewing = false;
        self.scope = None;
        self.status = "Inactive - no write or review authority is restored".into();
    }
}
