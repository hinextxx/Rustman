use super::*;

impl RustmanAppView {
    pub(in crate::gui::views::app_view) fn rebuild_mqtt_subscription_inputs(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let subscriptions = self.realtime.store.drafts.mqtt_subscriptions.clone();
        let mut new_inputs = Vec::new();
        let mut new_qos_selects = Vec::new();
        for subscription in subscriptions {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder("topic/name"));
            input.update(cx, |state, cx| {
                state.set_value(subscription.topic, window, cx);
            });
            let qos_select = cx.new(|cx| {
                SelectState::new(
                    SearchableVec::new(MQTT_QOS_OPTIONS.to_vec()),
                    mqtt_qos_index(subscription.qos),
                    window,
                    cx,
                )
            });
            new_inputs.push(input);
            new_qos_selects.push(qos_select);
        }
        self.realtime.mqtt_sub_inputs = new_inputs;
        self.realtime.mqtt_sub_qos_selects = new_qos_selects;
        self.wire_mqtt_subscription_inputs(cx);
    }

    pub(in crate::gui::views::app_view) fn wire_mqtt_subscription_inputs(&mut self, cx: &mut Context<Self>) {
        for (index, input) in self.realtime.mqtt_sub_inputs.iter().enumerate() {
            let handle = input.clone();
            cx.subscribe(
                &handle,
                move |view,
                      input: gpui_kit::Entity<InputState>,
                      event: &gpui_kit::component::input::InputEvent,
                      cx| {
                    if !realtime::draft_sync::accepts_input_event(view.realtime.is_hydrating_inputs, event) {
                        return;
                    }
                    let value = input.read(cx).value().to_string();
                    if let Some(subscription) =
                        view.realtime.store.drafts.mqtt_subscriptions.get_mut(index)
                    {
                        subscription.topic = value.clone();
                    }
                    view.queue_native_realtime_update(RealtimeMode::Mqtt, cx);
                    view.schedule_gui_session_save(cx);
                    if input_event_submits(event) {
                        view.subscribe_mqtt_subscription(index, cx);
                    }
                },
            )
            .detach();
        }
        for (index, select) in self.realtime.mqtt_sub_qos_selects.iter().enumerate() {
            let handle = select.clone();
            cx.subscribe(
                &handle,
                move |view,
                      select: gpui_kit::Entity<SelectState<SearchableVec<&'static str>>>,
                      _event: &gpui_kit::component::select::SelectEvent<SearchableVec<&'static str>>,
                      cx| {
                    if view.realtime.is_hydrating_inputs {
                        return;
                    }
                    let qos = mqtt_qos_from_selected_value(select.read(cx).selected_value().copied());
                    let Some(subscription) =
                        view.realtime.store.drafts.mqtt_subscriptions.get_mut(index)
                    else {
                        return;
                    };
                    subscription.qos = qos;
                    view.queue_native_realtime_update(RealtimeMode::Mqtt, cx);
                    view.schedule_gui_session_save(cx);
                },
            )
            .detach();
        }
    }

    pub(in crate::gui::views::app_view) fn add_mqtt_subscription(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.realtime.store.drafts.mqtt_subscriptions.len() >= 256 {
            self.set_local_error_message("At most 256 MQTT subscription definitions are supported", cx);
            return;
        }
        self.realtime
            .store
            .drafts
            .mqtt_subscriptions
            .push(MqttSubscriptionDraft::default());
        self.realtime.store.drafts.mqtt_active_sub = self
            .realtime
            .store
            .drafts
            .mqtt_subscriptions
            .len()
            .saturating_sub(1);
        self.rebuild_mqtt_subscription_inputs(window, cx);
        if let Some(input) = self.realtime.mqtt_sub_inputs.last() {
            input.update(cx, |state, cx| state.focus(window, cx));
        }
        self.queue_native_realtime_update(RealtimeMode::Mqtt, cx);
        self.schedule_gui_session_save(cx);
        self.set_local_toast_message("Added MQTT subscription", cx);
    }

    pub(in crate::gui::views::app_view) fn subscribe_mqtt_subscription(&mut self, index: usize, cx: &mut Context<Self>) {
        self.clear_local_status_error(cx);
        if self.realtime.mqtt.connection_state != ConnectionState::Connected {
            self.set_local_error_message("Connect to the MQTT broker before subscribing", cx);
            return;
        }
        let Some(subscription) = self
            .realtime
            .store
            .drafts
            .mqtt_subscriptions
            .get(index)
            .cloned()
        else {
            self.set_local_error_message("MQTT subscription is no longer available", cx);
            return;
        };
        let topic_template = subscription.topic.trim().to_string();
        if topic_template.is_empty() {
            self.set_local_error_message("MQTT subscription topic cannot be empty", cx);
            return;
        }
        if self
            .realtime
            .store
            .drafts
            .mqtt_subscriptions
            .iter()
            .enumerate()
            .any(|(other_index, other)| {
                other_index != index && other.topic.trim() == topic_template
            })
        {
            self.set_local_error_message("Already subscribed to this MQTT topic", cx);
            return;
        }
        let Some(topic) = self.resolve_environment_value_for_action(&topic_template, cx) else {
            return;
        };
        if let Err(error) = self.queue_mqtt_operation(topic_template.clone(), ProtocolOperation::MqttSubscribe { topic, qos: subscription.qos }) {
            self.set_local_error_message(error, cx);
            return;
        }
        self.open_mqtt_topic_log_tab(&topic_template, cx);
    }

    pub(in crate::gui::views::app_view) fn remove_mqtt_subscription(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.clear_local_status_error(cx);
        if index < self.realtime.store.drafts.mqtt_subscriptions.len() {
            let topic_template = self.realtime.store.drafts.mqtt_subscriptions[index]
                .topic
                .trim()
                .to_string();
            if self.realtime.mqtt.workflow.subscription(&topic_template).is_some_and(|live| live.status.locked()) {
                self.set_local_error_message("Unsubscribe and wait for confirmation before deleting this definition", cx);
                return;
            }
            self.realtime.mqtt.workflow.forget(&topic_template);
            self.remove_mqtt_topic_log_tab(&topic_template);
            self.realtime.store.drafts.mqtt_subscriptions.remove(index);
        } else {
            return;
        }
        if self.realtime.store.drafts.mqtt_active_sub
            >= self.realtime.store.drafts.mqtt_subscriptions.len()
        {
            self.realtime.store.drafts.mqtt_active_sub = self
                .realtime
                .store
                .drafts
                .mqtt_subscriptions
                .len()
                .saturating_sub(1);
        }
        self.rebuild_mqtt_subscription_inputs(window, cx);
        self.queue_native_realtime_update(RealtimeMode::Mqtt, cx);
        self.schedule_gui_session_save(cx);
        self.set_local_toast_message("Removed MQTT subscription", cx);
    }

    pub(in crate::gui::views::app_view) fn set_active_mqtt_subscription(&mut self, index: usize, cx: &mut Context<Self>) {
        if index >= self.realtime.store.drafts.mqtt_subscriptions.len() {
            return;
        }
        self.realtime.store.drafts.mqtt_active_sub = index;
        let topic = self.realtime.store.drafts.mqtt_subscriptions[index]
            .topic
            .clone();
        if !topic.trim().is_empty() {
            self.open_mqtt_topic_log_tab(&topic, cx);
        }
        self.schedule_gui_session_save(cx);
        cx.notify();
    }

    pub(in crate::gui::views::app_view) fn remove_mqtt_log_tab(&mut self, cx: &mut Context<Self>) {
        let index = self.realtime.store.drafts.mqtt_active_log;
        if index == 0 || self.realtime.store.drafts.mqtt_log_tabs.len() <= 1 {
            return;
        }
        if index < self.realtime.store.drafts.mqtt_log_tabs.len() {
            self.realtime.store.drafts.mqtt_log_tabs.remove(index);
        }
        self.realtime.store.drafts.mqtt_active_log = 0;
        self.realtime.mqtt.log_tab_index = 0;
        self.schedule_gui_session_save(cx);
        self.set_local_toast_message("Closed MQTT topic log", cx);
    }
}
