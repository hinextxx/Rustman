//! Received-topic discovery and explicit retained-delete admission.
use super::*;
use gpui_kit::component::{
    Disableable, WindowExt,
    dialog::DialogButtonProps,
    select::{Select, SelectEvent},
};

impl RustmanAppView {
    pub(in crate::gui::views::app_view) fn open_mqtt_observed_topics(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.realtime.mqtt.topics_request != self.realtime.store.drafts.mqtt_request_id
            || self.realtime.mqtt.topics.rows().is_empty()
        {
            self.set_local_toast_message(
                "No received topics for this request. Connect and subscribe first.",
                cx,
            );
            return;
        }
        let rows: Vec<_> = self
            .realtime
            .mqtt
            .topics
            .rows()
            .iter()
            .rev()
            .cloned()
            .collect();
        let omitted = self.realtime.mqtt.topics.omitted;
        let request = self.realtime.store.drafts.mqtt_request_id.clone();
        let workspace = self.workspaces.identity();
        let generation = self.realtime.mqtt.connection_generation;
        let options = rows.iter().map(|row| row.topic.clone()).collect::<Vec<_>>();
        let select = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(options),
                Some(IndexPath::default().row(0)),
                window,
                cx,
            )
            .searchable(true)
        });
        cx.subscribe(
            &select,
            |_, _, _: &SelectEvent<SearchableVec<String>>, cx| cx.notify(),
        )
        .detach();
        let owner = cx.entity();
        self.open_deferred_dialog(cx, move |dialog, window, cx| {
            let topic = select.read(cx).selected_value().cloned();
            let selected = topic.as_ref().and_then(|topic| rows.iter().find(|row| &row.topic == topic));
            let layout = ui_layout::DialogLayout::new(window.viewport_size(), px(760.));
            let mut body = layout.content().gap_2()
                .child(format!("Snapshot of {} received topics. {omitted} entries omitted/evicted. Up to 256 topics / 128 KiB metadata; counts restart after eviction or a new connection.", rows.len()))
                .child("Not broker-wide discovery. Retain describes the last received packet, not the broker's current retained store. No payloads are kept here.")
                .child(Select::new(&select).w_full());
            if let Some(row) = selected {
                body = body.child(format!("{} messages | last {} bytes | received {} | QoS {} | Retain {} | DUP {}", row.messages, row.last_payload_bytes, row.last_received, rustman_application::mqtt::qos_number(row.metadata.qos), row.metadata.retain, row.metadata.dup));
            }
            let owner = owner.clone(); let request = request.clone(); let workspace = workspace.clone();
            layout.frame(dialog).title(tr("Observed MQTT topics")).child(body)
                .child(Button::new("mqtt-use-observed-topic").label(tr("Set publish topic draft")).disabled(topic.is_none()).on_click(move |_, window, cx| {
                    let Some(topic) = topic.clone() else { return; };
                    owner.update(cx, |this, cx| {
                        if this.shutdown_pending || this.workspaces.frozen || this.workspaces.identity() != workspace || this.realtime.store.drafts.mqtt_request_id != request || this.realtime.mqtt.connection_generation != generation {
                            this.set_local_error_message("MQTT target changed; reopen observed topics", cx);
                            return;
                        }
                        this.realtime.mqtt_event_input.update(cx, |input, cx| input.set_value(topic.clone(), window, cx));
                        this.realtime.store.drafts.mqtt_event = topic;
                        this.queue_native_realtime_update(RealtimeMode::Mqtt, cx);
                        window.close_dialog(cx);
                        this.set_local_toast_message("Publish topic draft updated; nothing was published", cx);
                    });
                }))
        });
    }

    pub(in crate::gui::views::app_view) fn confirm_mqtt_retained_delete(
        &mut self,
        operation: ProtocolOperation,
        cx: &mut Context<Self>,
    ) {
        let ProtocolOperation::MqttPublish {
            topic,
            qos,
            retain: true,
            ref payload,
        } = operation
        else {
            return;
        };
        if !payload.is_empty() {
            return;
        }
        let generation = self.realtime.mqtt.connection_generation;
        let request = self.realtime.store.drafts.mqtt_request_id.clone();
        let workspace = self.workspaces.identity();
        let owner = cx.entity();
        self.open_deferred_confirmation(cx, move |dialog, _, _| {
            let owner = owner.clone(); let topic = topic.clone(); let request = request.clone(); let workspace = workspace.clone();
            dialog.title(tr("Remove retained MQTT message?"))
                .child(format!("Publish zero bytes with Retain to {topic} at QoS {}. This requests removal of the broker's retained message for exactly this topic and also publishes an empty live message. It is not a broker inventory query or subscriber delivery guarantee.", rustman_application::mqtt::qos_number(qos)))
                .confirm().button_props(DialogButtonProps::default().show_cancel(true).ok_text(tr("Publish retained deletion")).ok_variant(ButtonVariant::Danger).cancel_text(tr("Cancel")))
                .on_ok(move |_, _, cx| owner.update(cx, |this, cx| {
                    if this.shutdown_pending || this.workspaces.frozen || this.workspaces.identity() != workspace || this.realtime.store.drafts.mqtt_request_id != request || this.realtime.mqtt.connection_generation != generation || this.realtime.mqtt.connection_state != ConnectionState::Connected {
                        this.set_local_error_message("MQTT connection changed; retained deletion was not sent", cx);
                        return false;
                    }
                    match this.queue_mqtt_operation(topic.clone(), ProtocolOperation::MqttPublish { topic: topic.clone(), payload: vec![], qos, retain: true }) {
                        Ok(()) => { this.append_mqtt_log("Client", "Retained deletion queued; broker state is not independently verified", Some(topic.clone())); cx.notify(); true }
                        Err(error) => { this.set_local_error_message(error, cx); false }
                    }
                }))
        });
    }
}
