use gpui_kit::component::input::Editor;
use super::*;
use crate::gui::views::app_view::ui_layout::FORM_CONTROL_HEIGHT;
use gpui_kit::component::Disableable;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::form::{Field, Form, field, h_form};
use gpui_kit::component::input::Input;
use gpui_kit::component::label::Label;
use gpui_kit::component::select::Select;
use gpui_kit::component::switch::Switch;

const MQTT_SIDEBAR_WIDTH: Pixels = px(240.);
const MQTT_SUBSCRIPTION_PADDING: Pixels = PANEL_PADDING;

fn mqtt_subscription_content() -> Div {
    // Resolve the native ListItem/Form percentage-width cycle against the fixed sidebar.
    v_flex()
        .w(MQTT_SIDEBAR_WIDTH - px(2.) - MQTT_SUBSCRIPTION_PADDING * 2.)
        .min_w_0()
        .gap_2()
}

fn mqtt_config_form() -> Form {
    h_form().with_size(FORM_CONTROL_SIZE).label_width(px(128.))
}

fn mqtt_config_control_slot() -> Div {
    h_flex()
        .w_full()
        .min_w_0()
        .h(FORM_CONTROL_HEIGHT)
        .flex_shrink_0()
        .items_center()
}

fn mqtt_config_field(label: &'static str, control: impl IntoElement) -> Field {
    field()
        .label(tr(label))
        .items_center()
        .child(mqtt_config_control_slot().child(control))
}

fn mqtt_config_input(label: &'static str, input: &Entity<InputState>) -> Field {
    mqtt_config_field(
        label,
        Input::new(input)
            .with_size(FORM_CONTROL_SIZE)
            .cleanable(true)
            .w_full(),
    )
}

fn mqtt_connection_button_label(state: ConnectionState) -> &'static str {
    protocol_connection_button_label(state, "Connect", "Disconnect", "Disconnecting")
}

fn mqtt_can_publish(state: ConnectionState, topic: &str, message: &str) -> bool {
    state == ConnectionState::Connected && !topic.trim().is_empty() && !message.trim().is_empty()
}

impl RustmanAppView {
    pub(super) fn render_realtime_mqtt(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        h_flex()
            .flex_1()
            .w_full()
            .h_full()
            .min_w_0()
            .min_h_0()
            .items_start()
            .gap(WORKSPACE_GAP)
            .child(
                v_flex()
                    .flex_1()
                    .h_full()
                    .min_w_0()
                    .min_h_0()
                    .gap(WORKSPACE_GAP)
                    .child(self.render_realtime_mqtt_header(window, cx))
                    .child(self.render_realtime_mqtt_body(window, cx)),
            )
            .child(self.render_mqtt_sidebar(cx))
    }

    pub(super) fn render_realtime_mqtt_header(&self, window: &Window, cx: &Context<Self>) -> impl IntoElement {
        let state = self.realtime.mqtt.connection_state;
        let is_active = state != ConnectionState::Disconnected;

        ui_layout::connection_row()
            .p(PANEL_PADDING)
            .bg(cx.theme().secondary)
            .border_1()
            .border_color(cx.theme().border)
            .rounded(cx.theme().radius)
            .child(connection_field("Broker URL", ConnectionWidth::text("localhost:1883", 420.).accessory(),
                Input::new(&self.realtime.mqtt_url_input).with_size(FORM_CONTROL_SIZE).w_full().cleanable(true).disabled(is_active), window, cx))
            .child(connection_field("Client ID", ConnectionWidth::text("rustman-client", 240.).accessory(),
                Input::new(&self.realtime.mqtt_client_id_input).with_size(FORM_CONTROL_SIZE).w_full().cleanable(true).disabled(is_active), window, cx))
                    .child(self.endpoint_variables_button(variable_authoring::Endpoint::Realtime(RealtimeMode::Mqtt), cx))
                    .child(Button::new("mqtt-tls").label("TLS").with_size(FORM_CONTROL_SIZE).disabled(is_active)
                        .on_click(cx.listener(|this, _, window, cx| {
                            if let Some(id) = this.realtime.store.drafts.mqtt_request_id.clone() { this.select_tls_for_request(id, window, cx); }
                            else { this.set_local_toast_message("Create or save this request before configuring TLS", cx); }
                        })))
                    .child(self.render_native_realtime_request_actions(RealtimeMode::Mqtt, cx))
                    .child(Button::new("mqtt-observed-topics").label(tr("Topics")).with_size(FORM_CONTROL_SIZE)
                        .tooltip(tr("Inspect received topics; not broker-wide discovery"))
                        .on_click(cx.listener(|this, _, window, cx| this.open_mqtt_observed_topics(window, cx))))
                    .child(
                        Button::new("mqtt-save")
                            .with_size(FORM_CONTROL_SIZE)
                            .ghost()
                            .icon(Icon::new(IconName::File).size(px(14.)))
                            .label(tr("Save"))
                            .tooltip(tr("Save the MQTT request"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.save_native_realtime_request(RealtimeMode::Mqtt, cx);
                            })),
                    )
                    .child(
                        ui_layout::stateful_action(("mqtt-connect", protocol_connection_button_state_key(state)), ["Connect", "Disconnect", "Disconnecting", "Cancel"], window, cx)
                            .with_variant(if state == ConnectionState::Disconnected {
                                ButtonVariant::Primary
                            } else {
                                ButtonVariant::Secondary
                            })
                            .disabled(state == ConnectionState::Disconnecting)
                            .label(mqtt_connection_button_label(state))
                            .tooltip(match state {
                                ConnectionState::Disconnected => "Connect and restore subscriptions; publish drafts are never replayed.",
                                ConnectionState::Disconnecting => {
                                    "Waiting for the MQTT connection to close"
                                }
                                _ => "Disconnect from the MQTT broker",
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.toggle_mqtt_connected(cx);
                            })),
                    )
    }

    pub(super) fn render_realtime_mqtt_body(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        v_flex()
            .flex_1()
            .min_h_0()
            .gap(WORKSPACE_GAP)
            .child(
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .border_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().background)
                    .child(
                        if self.realtime.mqtt.connection_state == ConnectionState::Connected {
                            v_flex()
                                .flex_1()
                                .w_full()
                                .min_w_0()
                                .min_h_0()
                                .overflow_hidden()
                                .when(
                                    self.realtime
                                        .store
                                        .drafts
                                        .mqtt_log_tabs
                                        .get(self.realtime.store.drafts.mqtt_active_log)
                                        .is_none_or(|tab| {
                                            crate::gui::realtime::mqtt_log_tab_is_all(tab)
                                        }),
                                    |this| this.child(self.render_mqtt_event_row(cx)),
                                )
                                .child(self.render_mqtt_message_panel(cx))
                                .into_any_element()
                        } else {
                            self.render_realtime_mqtt_disconnected(cx)
                                .into_any_element()
                        },
                    ),
            )
            .child(self.render_mqtt_log_windows(window, cx))
    }

    pub(super) fn render_realtime_mqtt_disconnected(&self, cx: &Context<Self>) -> impl IntoElement {
        v_flex()
            .flex_1()
            .min_h_0()
            .child(
                self.render_section_header(
                    cx,
                    "Connection Config",
                    Switch::new("mqtt-clean-session")
                                .tooltip("When disabled, the broker may retain subscriptions beyond saved definitions")
                        .small()
                        .label(tr("Clean Session"))
                        .checked(self.realtime.store.drafts.mqtt_clean_session)
                        .on_click(cx.listener(|this, checked: &bool, _, cx| {
                            this.realtime.store.drafts.mqtt_clean_session = *checked;
                            this.queue_native_realtime_update(RealtimeMode::Mqtt, cx);
                            this.schedule_gui_session_save(cx);
                            cx.notify();
                        })),
                ),
            )
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .items_start()
                    .child(fill_scroll_viewport(
                        "mqtt-session-config",
                        v_flex().w_full().min_w_0().p(PANEL_PADDING).gap(WORKSPACE_GAP).child(
                            mqtt_config_form()
                                .child(mqtt_config_input(
                                    "Username",
                                    &self.realtime.mqtt_username_input,
                                ))
                                .child(mqtt_config_field(
                                    "Password",
                                    Input::new(&self.realtime.mqtt_password_input)
                                        .with_size(FORM_CONTROL_SIZE)
                                        .cleanable(true)
                                        .mask_toggle()
                                        .w_full(),
                                ))
                                .child(mqtt_config_input(
                                    "Keep alive (s)",
                                    &self.realtime.mqtt_keep_alive_input,
                                )),
                        ).child(credential_policy::saved_literal_hint()),
                    ))
                    .child(
                        v_flex()
                            .flex_1()
                            .h_full()
                            .min_w_0()
                            .min_h_0()
                            .border_l_1()
                            .border_color(cx.theme().border)
                            .child(fill_scroll_viewport(
                                "mqtt-last-will-config",
                                div().w_full().p(PANEL_PADDING).child(
                                    mqtt_config_form()
                                        .child(mqtt_config_input(
                                            "Last Will Topic",
                                            &self.realtime.mqtt_last_will_topic_input,
                                        ))
                                        .child(mqtt_config_input(
                                            "Last Will Message",
                                            &self.realtime.mqtt_last_will_message_input,
                                        ))
                                        .child(mqtt_config_field(
                                            "Last Will QoS",
                                            Select::new(&self.realtime.mqtt_last_will_qos_select)
                                                .with_size(FORM_CONTROL_SIZE)
                                                .w_full(),
                                        ))
                                        .child(mqtt_config_field(
                                            "Last Will Retain",
                                            Switch::new("mqtt-last-will-retain")
                                                .small()
                                                .checked(
                                                    self.realtime
                                                        .store
                                                        .drafts
                                                        .mqtt_last_will_retain,
                                                )
                                                .on_click(cx.listener(
                                                    |this, checked: &bool, _, cx| {
                                                        this.realtime
                                                            .store
                                                            .drafts
                                                            .mqtt_last_will_retain = *checked;
                                                        this.queue_native_realtime_update(
                                                            RealtimeMode::Mqtt,
                                                            cx,
                                                        );
                                                        this.schedule_gui_session_save(cx);
                                                        cx.notify();
                                                    },
                                                )),
                                        )),
                                ),
                            )),
                    ),
            )
    }

    pub(super) fn render_mqtt_log_windows(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        v_flex()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .border_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().background)
            .child(
                div()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().tab_bar)
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .child(
                                self.workspace_tabs("mqtt-log-tabs", self.realtime.store.drafts.mqtt_active_log)
                                    .flex_1()
                                    .min_w_0()
                                    .menu(true)
                                    .bg(cx.theme().tab_bar)
                                    .on_click(cx.listener(|this, ix: &usize, _, cx| {
                                        this.set_mqtt_log_tab(*ix, cx);
                                    }))
                                    .children(
                                        self.realtime
                                            .store
                                            .drafts
                                            .mqtt_log_tabs
                                            .iter()
                                            .map(|label| Tab::new().label(label.clone())),
                                    ),
                            )
                            .child(
                                h_flex().gap_1().px_2().child(
                                    Button::new("mqtt-log-remove")
                                        .xsmall()
                                        .ghost()
                                        .icon(Icon::new(IconName::Delete).size(px(12.)))
                                        .tooltip(tr("Close active topic log"))
                                        .disabled(self.realtime.store.drafts.mqtt_active_log == 0)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.remove_mqtt_log_tab(cx);
                                        })),
                                ),
                            ),
                    ),
            )
            .child(self.render_mqtt_log_panel(window, cx))
    }

    pub(super) fn render_mqtt_sidebar(&self, cx: &Context<Self>) -> impl IntoElement {
        v_flex()
            .w(MQTT_SIDEBAR_WIDTH)
            .flex_shrink_0()
            .h_full()
            .min_h_0()
            .border_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().background)
            .child(
                h_flex()
                    .flex_shrink_0()
                    .items_center()
                    .justify_between()
                    .px_3()
                    .py_2()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().secondary)
                    .child(
                        Label::new(tr("Subscriptions").to_string())
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .font_weight(gpui_kit::FontWeight::BOLD),
                    )
                    .child(
                        h_flex()
                            .gap_1()
                            .child(
                                Button::new("mqtt-sub-add")
                                    .xsmall()
                                    .ghost()
                                    .icon(Icon::new(IconName::Plus).size(px(14.)))
                                    .tooltip(tr("Add an MQTT subscription"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.add_mqtt_subscription(window, cx);
                                    })),
                            )
                            .child(
                                Button::new("mqtt-sub-docs")
                                    .xsmall()
                                    .ghost()
                                    .icon(Icon::new(IconName::ExternalLink).size(px(14.)))
                                    .tooltip(tr("Open MQTT documentation"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        cx.open_url("https://docs.hoppscotch.io/documentation/features/realtime-api-testing/mqtt");
                                        this.set_local_toast_message("Opened MQTT documentation", cx);
                                    })),
                            ),
                    ),
            )
            .child(if self.realtime.mqtt_sub_inputs.is_empty() {
                centered_content(
                    "mqtt-subscriptions-empty",
                    self.render_empty_state_content(
                        cx,
                        "No subscriptions yet",
                        "Add a topic to receive messages.",
                    )
                    // Resolve percentage-width children against the fixed inspector width.
                    .w(MQTT_SIDEBAR_WIDTH - px(2.))
                    .child(
                        Button::new("mqtt-sub-empty-add")
                            .small()
                            .with_variant(ButtonVariant::Secondary)
                            .label(tr("New subscription"))
                            .icon(Icon::new(IconName::Plus).size(px(14.)))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.add_mqtt_subscription(window, cx);
                            })),
                    ),
                )
                .into_any_element()
            } else {
                fill_scroll_viewport(
                    "mqtt-subscriptions-list",
                    v_flex().w_full().min_w_0().children(
                        self.realtime
                            .mqtt_sub_inputs
                            .iter()
                            .zip(self.realtime.mqtt_sub_qos_selects.iter())
                            .enumerate()
                            .map(|(ix, (input, qos_select))| {
                                self.render_mqtt_topic_row(
                                    cx,
                                    ix,
                                    input,
                                    qos_select,
                                    ix == self.realtime.store.drafts.mqtt_active_sub,
                                )
                            }),
                    ),
                )
                .into_any_element()
            })
    }

    fn render_mqtt_message_panel(&self, cx: &Context<Self>) -> impl IntoElement {
        let message_is_empty = self.realtime.store.drafts.mqtt_message.is_empty();
        let content_type = self
            .realtime
            .mqtt
            .message_type_select
            .read(cx)
            .selected_value()
            .copied()
            .unwrap_or("JSON");
        let is_json = content_type == "JSON";
        let draft = &self.realtime.store.drafts;
        let payload_status = super::payload_authoring::message_status(draft.mqtt_encoding, &draft.mqtt_message);

        v_flex()
            .flex_1()
            .min_h_0()
            .child(
                self.render_section_header(
                    cx,
                    "Message",
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .justify_end()
                        .gap_1()
                        .items_center()
                        .child(
                            Select::new(&self.realtime.mqtt.message_type_select)
                                .small()
                                .w(px(105.)),
                        )
                        .child(Label::new(payload_status).text_xs().text_color(cx.theme().muted_foreground))
                        .child(
                            Button::new("mqtt-message-docs")
                                .xsmall()
                                .ghost()
                                .icon(Icon::new(IconName::ExternalLink).size(px(14.)))
                                .tooltip(tr("Open Realtime API documentation"))
                                .on_click(|_, _, cx| {
                                    cx.open_url("https://docs.hoppscotch.io/documentation/features/realtime-api-testing");
                                }),
                        )
                        .child(
                            Button::new("mqtt-message-clear")
                                .xsmall()
                                .ghost()
                                .icon(Icon::new(IconName::Delete).size(px(14.)))
                                .disabled(message_is_empty)
                                .tooltip(tr("Clear the MQTT message"))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.clear_mqtt_message(window, cx);
                                })),
                        )
                        .child(
                            Button::new("mqtt-message-wrap")
                                .xsmall()
                                .ghost()
                                .selected(self.realtime.mqtt.message_soft_wrap)
                                .icon(Icon::new(IconName::Maximize).size(px(14.)))
                                .tooltip(tr("Toggle MQTT message line wrap"))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.toggle_mqtt_message_soft_wrap(window, cx);
                                })),
                        )
                        .child(
                            Button::new("mqtt-message-prettify")
                                .xsmall()
                                .ghost()
                                .disabled(message_is_empty || !is_json)
                                .icon(Icon::new(IconName::Replace).size(px(14.)))
                                .tooltip(if is_json {
                                    "Format the MQTT message as JSON"
                                } else {
                                    "JSON formatting requires JSON content"
                                })
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.prettify_mqtt_message(window, cx);
                                })),
                        )
                        .child(
                            Button::new("mqtt-message-import")
                                .xsmall()
                                .ghost()
                                .icon(Icon::new(IconName::File).size(px(14.)))
                                .tooltip("Load payload file (256 KiB maximum); Hex preserves arbitrary bytes")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.prompt_for_mqtt_message_file(cx);
                                })),
                        ),
                ),
            )
            .child(self.render_mqtt_publish_controls(cx))
            .child(
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .p(PANEL_PADDING)
                    .child(Editor::new(&self.realtime.mqtt_message_input).h_full()),
            )
    }

    fn render_mqtt_publish_controls(&self, cx: &Context<Self>) -> impl IntoElement {
        let state = self.realtime.mqtt.connection_state;
        let topic = mqtt_publish_topic_template(&self.realtime.store.drafts);
        let message = self.realtime.store.drafts.mqtt_message.as_str();
        let can_publish = mqtt_can_publish(state, topic, message)
            || (state == ConnectionState::Connected && !topic.trim().is_empty()
                && self.realtime.store.drafts.mqtt_encoding != rustman_application::payloads::PayloadEncoding::Json);
        h_flex()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .items_center()
            .gap(WORKSPACE_GAP)
            .px_3()
            .py_2()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                h_flex()
                    .items_center()
                    .gap_2()
                    .child(
                        Label::new(tr("QoS"))
                            .text_xs()
                            .text_color(cx.theme().muted_foreground),
                    )
                    .child(
                        Select::new(&self.realtime.mqtt_publish_qos_select)
                            .with_size(FORM_CONTROL_SIZE)
                            .w(px(190.)),
                    ),
            )
            .child(
                Switch::new("mqtt-publish-retain")
                    .small()
                    .label(tr("Retain"))
                    .checked(self.realtime.store.drafts.mqtt_publish_retain)
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.realtime.store.drafts.mqtt_publish_retain = *checked;
                        this.queue_native_realtime_update(RealtimeMode::Mqtt, cx);
                        this.schedule_gui_session_save(cx);
                        cx.notify();
                    })),
            )
            .child(
                form_action("mqtt-publish")
                    .with_variant(ButtonVariant::Primary)
                    .label(tr("Publish"))
                    .icon(Icon::new(IconName::ArrowRight).size(px(14.)))
                    .disabled(!can_publish)
                    .tooltip(match state {
                        ConnectionState::Connected if topic.trim().is_empty() => {
                            "Enter an MQTT publish topic"
                        }
                        ConnectionState::Connected if message.is_empty() && can_publish => {
                            "Publish an empty payload (with Retain, this removes the retained message)"
                        }
                        ConnectionState::Connected => "Publish the MQTT message",
                        _ => "Connect to the MQTT broker before publishing",
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.publish_mqtt_message(cx);
                    })),
            )
            .child(
                Checkbox::new("mqtt-clear-on-send")
                    .label(tr("Clear input"))
                    .checked(self.realtime.mqtt.clear_input_on_send)
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.realtime.mqtt.clear_input_on_send = *checked;
                        cx.notify();
                    })),
            )
    }

    fn render_mqtt_log_panel(
        &self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let active_filter = self
            .realtime
            .store
            .drafts
            .mqtt_log_tabs
            .get(self.realtime.store.drafts.mqtt_active_log)
            .map(|tab| self.resolve_environment_template(tab))
            .unwrap_or_else(|| crate::gui::realtime::MQTT_ALL_TOPICS_TAB.to_string());
        let visible_logs: Vec<_> = self
            .realtime
            .mqtt
            .logs
            .iter()
            .enumerate()
            .filter_map(|(index, entry)| {
                crate::gui::realtime::mqtt_log_tab_matches_destination(
                    &active_filter,
                    entry.destination.as_deref(),
                )
                .then_some((index, entry))
            })
            .collect();

        v_flex()
            .h(px(180.))
            .min_h(px(120.))
            .border_t_1()
            .border_color(cx.theme().border)
            .child(self.render_section_header(
                cx,
                "MQTT Log",
                self.render_realtime_log_controls(cx, RealtimeLogKind::Mqtt),
            ))
            .child(self.render_virtual_log(
                crate::gui::views::app_view::realtime::logs::TrafficScope::Mqtt,
                visible_logs.into_iter().map(|(index, entry)| (RealtimeLogTarget::Mqtt(index), entry.expanded)).collect(),
                &self.realtime.mqtt.log_scroll,
                ("No MQTT events yet", "Connect and subscribe to inspect topic events."),
                cx,
            ))
    }

    pub(super) fn render_mqtt_event_row(&self, cx: &Context<Self>) -> impl IntoElement {
        h_flex()
            .flex_shrink_0()
            .w_full()
            .min_w_0()
            .items_center()
            .gap_2()
            .px_3()
            .py_2()
            .border_b_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().secondary)
            .child(
                Icon::new(IconName::Bell)
                    .size(px(12.))
                    .text_color(cx.theme().green),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(Input::new(&self.realtime.mqtt_event_input).w_full()),
            )
    }

    pub(super) fn render_mqtt_topic_row(
        &self,
        cx: &Context<Self>,
        index: usize,
        input: &gpui_kit::Entity<gpui_kit::component::input::InputState>,
        qos_select: &gpui_kit::Entity<
            gpui_kit::component::select::SelectState<
                gpui_kit::component::select::SearchableVec<&'static str>,
            >,
        >,
        active: bool,
    ) -> impl IntoElement {
        let connected = self.realtime.mqtt.connection_state == ConnectionState::Connected;
        let topic_is_empty = self
            .realtime
            .store
            .drafts
            .mqtt_subscriptions
            .get(index)
            .is_none_or(|subscription| subscription.topic.trim().is_empty());

        let key = self.realtime.store.drafts.mqtt_subscriptions.get(index).map(|row| row.topic.trim()).unwrap_or_default();
        let status = self.realtime.mqtt.workflow.subscription(key).map(|live| live.status.clone()).unwrap_or_default();
        let locked = status.locked();
        let can_unsubscribe = status.can_unsubscribe();

        navigation_list_item(gpui_kit::ElementId::Name(format!("mqtt-topic-{index}").into()), cx.theme())
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .px(MQTT_SUBSCRIPTION_PADDING)
            .py(PANEL_PADDING)
            .border_b_1()
            .border_color(cx.theme().border)
            .bg(if active {
                cx.theme().secondary
            } else {
                cx.theme().background
            })
            .child(
                mqtt_subscription_content()
                    .child(div().text_xs().text_color(cx.theme().muted_foreground).child(if connected { status.label() } else { tr("Disconnected").into() }))
                    .child(
                        h_form()
                            .with_size(FORM_CONTROL_SIZE)
                            .label_width(px(40.))
                            .child(mqtt_config_field(
                                "Topic",
                                Input::new(input).with_size(FORM_CONTROL_SIZE).w_full().disabled(locked),
                            ))
                            .child(mqtt_config_field(
                                "QoS",
                                Select::new(qos_select)
                                    .disabled(locked)
                                    .with_size(FORM_CONTROL_SIZE)
                                    .w_full(),
                            )),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                Button::new(("mqtt-sub-select", index))
                                    .small()
                                    .ghost()
                                    .selected(active)
                                    .label(tr("Topic log"))
                                    .icon(if active {
                                        IconName::Check
                                    } else {
                                        IconName::Inbox
                                    })
                                    .tooltip(tr("Open this MQTT topic log"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.set_active_mqtt_subscription(index, cx);
                                    })),
                            )
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap_1()
                                    .child(
                                        Button::new(("mqtt-subscribe", index))
                                            .small()
                                            .ghost()
                                            .icon(IconName::ArrowRight)
                                            .accessibility_label(tr("Subscribe to MQTT topic"))
                                            .disabled(!connected || topic_is_empty || locked)
                                            .tooltip(if connected {
                                                "Subscribe to this MQTT topic"
                                            } else {
                                                "Connect to the MQTT broker before subscribing"
                                            })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.subscribe_mqtt_subscription(index, cx);
                                            })),
                                    )
                                    .child(
                                        Button::new(("mqtt-live-unsubscribe", index))
                                            .small().ghost().icon(IconName::Close)
                                            .accessibility_label(tr("Unsubscribe from MQTT topic; keep definition"))
                                            .disabled(!connected || !can_unsubscribe)
                                            .tooltip(tr("Cancel the live subscription; keep its saved definition"))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.unsubscribe_mqtt_subscription(index, cx);
                                            })),
                                    )
                                    .child(
                                        Button::new(("mqtt-unsub", index))
                                            .small()
                                            .ghost()
                                            .icon(IconName::Delete)
                                            .accessibility_label(tr("Remove MQTT subscription definition"))
                                            .disabled(locked)
                                            .tooltip(tr("Delete definition (unsubscribe first if active)"))
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.remove_mqtt_subscription(index, window, cx);
                                            })),
                                    ),
                            ),
                    ),
            )
    }
}
