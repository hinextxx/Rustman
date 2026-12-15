use super::*;

impl PubSubPanel {
    pub(in crate::gui::views::app_view::redis) fn new(
        window: &mut Window,
        cx: &mut Context<RedisWorkspace>,
    ) -> Self {
        let panel = Self {
            subscription_saved: false,
            publication_saved: false,
            mode: RedisSubscriptionMode::Exact,
            mode_select: RedisWorkspace::select(vec!["Channel", "Pattern"], window, cx),
            channel: RedisWorkspace::input(
                "",
                "Subscription channel or pattern (empty is valid)",
                window,
                cx,
            ),
            channel_encoding: SocketEncoding::Text,
            channel_select: RedisWorkspace::select(vec!["Text", "Hex"], window, cx),
            publish_channel: RedisWorkspace::input(
                "",
                "Publish channel (empty is valid)",
                window,
                cx,
            ),
            publish_encoding: SocketEncoding::Text,
            publish_select: RedisWorkspace::select(vec!["Text", "Hex"], window, cx),
            payload: cx.new(|cx| {
                EditorState::new(window, cx)
                    .localized_placeholder("Payload - up to 64 KiB including channel bytes", window, cx)
            }),
            payload_encoding: PayloadEncoding::Text,
            payload_select: RedisWorkspace::select(vec!["Text", "JSON", "Hex"], window, cx),
            client: None,
            stop: None,
            removal: CancellationToken::new(),
            closing: false,
            generation: uuid::Uuid::new_v4(),
            job: None,
            subscription_status: "Inactive - subscribe explicitly; no replay or reconnect".into(),
            subscription_scope: String::new(),
            publish_stop: None,
            publish_generation: uuid::Uuid::new_v4(),
            publish_job: None,
            publish_scope: None,
            publish_status: "Publish is a separate one-shot operation; no subscription is required"
                .into(),
            receipts: VecDeque::new(),
            selected: None,
            sequence: 0,
            evicted: 0,
        };
        cx.observe(&panel.payload, |_, _, cx| cx.notify()).detach();
        cx.subscribe(
            &panel.mode_select,
            |this, _, event: &SelectEvent<SearchableVec<&'static str>>, cx| {
                let SelectEvent::Confirm(Some(value)) = event else {
                    return;
                };
                this.pubsub.mode = if *value == "Pattern" {
                    RedisSubscriptionMode::Pattern
                } else {
                    RedisSubscriptionMode::Exact
                };
                cx.notify();
            },
        )
        .detach();
        for (select, publication) in [
            (&panel.channel_select, false),
            (&panel.publish_select, true),
        ] {
            cx.subscribe_in(
                select,
                window,
                move |this, _, event: &SelectEvent<SearchableVec<&'static str>>, window, cx| {
                    let SelectEvent::Confirm(Some(value)) = event else {
                        return;
                    };
                    this.change_channel_encoding(
                        publication,
                        if *value == "Hex" {
                            SocketEncoding::Hex
                        } else {
                            SocketEncoding::Text
                        },
                        window,
                        cx,
                    );
                },
            )
            .detach();
        }
        cx.subscribe_in(
            &panel.payload_select,
            window,
            |this, _, event: &SelectEvent<SearchableVec<&'static str>>, window, cx| {
                let SelectEvent::Confirm(value) = event;
                let Some(next) = value.and_then(PayloadEncoding::from_label) else {
                    return;
                };
                let panel = &mut this.pubsub;
                if next == panel.payload_encoding {
                    return;
                }
                let input = panel.payload.read(cx).value().to_string();
                let converted = if input.is_empty() {
                    Ok(String::new())
                } else {
                    rustman_application::payloads::prepare(panel.payload_encoding, &input)
                        .and_then(|bytes| rustman_application::payloads::file_input(next, bytes))
                };
                match converted {
                    Ok(value) => {
                        panel.payload_encoding = next;
                        panel
                            .payload
                            .update(cx, |state, cx| state.set_value(value, window, cx));
                    }
                    Err(error) => {
                        this.status = error;
                        panel.payload_select.update(cx, |state, cx| {
                            state.set_selected_value(&panel.payload_encoding.label(), window, cx)
                        });
                    }
                }
                cx.notify();
            },
        )
        .detach();
        panel
    }

    pub(in crate::gui::views::app_view::redis) fn capture_subscription(
        &self,
        cx: &App,
    ) -> Option<RedisPubSubDefinition> {
        let draft = RedisPubSubDefinition {
            mode: self.mode,
            channel: self.channel.read(cx).value().to_string(),
            encoding: self.channel_encoding,
        };
        (self.subscription_saved || draft != RedisPubSubDefinition::default()).then_some(draft)
    }

    pub(in crate::gui::views::app_view::redis) fn capture_publication(
        &self,
        cx: &App,
    ) -> Option<RedisPublicationDefinition> {
        let draft = RedisPublicationDefinition {
            channel: self.publish_channel.read(cx).value().to_string(),
            channel_encoding: self.publish_encoding,
            payload: self.payload.read(cx).value().to_string(),
            payload_encoding: self.payload_encoding,
        };
        (self.publication_saved || draft != RedisPublicationDefinition::default()).then_some(draft)
    }

    pub(in crate::gui::views::app_view::redis) fn hydrate(
        &mut self,
        subscription: Option<RedisPubSubDefinition>,
        publication: Option<RedisPublicationDefinition>,
        window: &mut Window,
        cx: &mut Context<RedisWorkspace>,
    ) {
        self.subscription_saved = subscription.is_some();
        self.publication_saved = publication.is_some();
        let subscription = subscription.unwrap_or_default();
        let publication = publication.unwrap_or_default();
        self.mode = subscription.mode;
        self.channel_encoding = subscription.encoding;
        self.publish_encoding = publication.channel_encoding;
        self.payload_encoding = publication.payload_encoding;
        for (input, value) in [
            (&self.channel, subscription.channel),
            (&self.publish_channel, publication.channel),
        ] {
            input.update(cx, |state, cx| state.set_value(value, window, cx));
        }
        self.payload.update(cx, |state, cx| {
            state.set_value(publication.payload, window, cx)
        });
        for (select, value) in [
            (
                &self.mode_select,
                if self.mode == RedisSubscriptionMode::Pattern {
                    "Pattern"
                } else {
                    "Channel"
                },
            ),
            (&self.channel_select, encoding_label(self.channel_encoding)),
            (&self.publish_select, encoding_label(self.publish_encoding)),
            (&self.payload_select, self.payload_encoding.label()),
        ] {
            select.update(cx, |state, cx| state.set_selected_value(&value, window, cx));
        }
        self.clear_receipts();
        self.subscription_scope.clear();
        self.subscription_status = "Inactive - no subscription or message is restored".into();
        self.publish_scope = None;
        self.publish_status = "Inactive - no publication is replayed".into();
    }
}

fn encoding_label(encoding: SocketEncoding) -> &'static str {
    if encoding == SocketEncoding::Hex {
        "Hex"
    } else {
        "Text"
    }
}

impl RedisWorkspace {
    fn change_channel_encoding(
        &mut self,
        publication: bool,
        next: SocketEncoding,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let panel = &mut self.pubsub;
        let (input, select, encoding) = if publication {
            (
                &panel.publish_channel,
                &panel.publish_select,
                &mut panel.publish_encoding,
            )
        } else {
            (
                &panel.channel,
                &panel.channel_select,
                &mut panel.channel_encoding,
            )
        };
        if *encoding == next {
            return;
        }
        let result = encoding
            .decode(&input.read(cx).value())
            .map_err(|error| error.to_string())
            .and_then(|bytes| {
                if next == SocketEncoding::Text {
                    String::from_utf8(bytes).map_err(|_| {
                        "Binary channel cannot be represented as UTF-8; keep Hex".into()
                    })
                } else {
                    Ok(next.display(&bytes))
                }
            });
        match result {
            Ok(value) => {
                *encoding = next;
                input.update(cx, |state, cx| state.set_value(value, window, cx));
            }
            Err(error) => {
                self.status = error;
                select.update(cx, |state, cx| {
                    state.set_selected_value(&encoding_label(*encoding), window, cx)
                });
            }
        }
        cx.notify();
    }
}
