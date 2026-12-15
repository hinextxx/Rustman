use crate::gui::i18n::LocalizedOption;
use super::RealtimeState;
use crate::gui::intent::GuiIntent;
use crate::gui::views::app_view::{
    input_event_submits, input_event_uses_send_shortcut, mqtt_qos_from_selected_value, realtime,
    state::RealtimeMode, RustmanAppView,
};
use gpui_kit::{Context, Subscription, Window};
use gpui_kit::component::{
    select::{SearchableVec, SelectState},
};

impl RealtimeState {
    pub(super) fn bind_editors(
        &self,
        _window: &mut Window,
        cx: &mut Context<RustmanAppView>,
    ) -> Vec<Subscription> {
        vec![
            cx.subscribe(
                &self.websocket_url_input,
                move |view,
                      input,
                      event: &gpui_kit::component::input::InputEvent,
                      cx| {
                    if view.rest.is_hydrating_editor {
                        return;
                    }
                    if view.rest.is_hydrating_editor || view.active_request().method != "WS" {
                        return;
                    }
                    let value = input.read(cx).value().to_string();
                    view.queue_gui_intent(
                        GuiIntent::SetRequestUrl {
                            request_id: view.rest.active_request_id.clone(),
                            url: value,
                        },
                        cx,
                    );
                    if input_event_submits(event) {
                        view.toggle_active_websocket_connection(cx);
                    }
                },
            ),
            cx.subscribe(&self.message_input, |view, _, event, cx| {
                if view.rest.is_hydrating_editor || view.active_request().method != "WS"
                    || matches!(event, gpui_kit::component::input::InputEvent::Focus | gpui_kit::component::input::InputEvent::Blur) { return; }
                view.realtime.payload_file_generation = view.realtime.payload_file_generation.wrapping_add(1);
                view.queue_websocket_payload(false, cx);
                if input_event_uses_send_shortcut(event) { view.execute_send_shortcut(cx); }
            }),
            cx.subscribe_in(&self.message_type_select, _window, |view, _, event, window, cx| {
                if view.rest.is_hydrating_editor || view.active_request().method != "WS" { return; }
                let gpui_kit::component::select::SelectEvent::Confirm(Some(kind)) = event else { return; };
                let encoding = match *kind {
                    "Text" | "Close" => rustman_application::payloads::PayloadEncoding::Text,
                    _ => rustman_application::payloads::PayloadEncoding::Hex,
                };
                view.change_websocket_authoring(kind, encoding, window, cx);
            }),
            cx.subscribe_in(&self.message_encoding_select, _window, |view, _, event, window, cx| {
                if view.rest.is_hydrating_editor || view.active_request().method != "WS" { return; }
                let gpui_kit::component::select::SelectEvent::Confirm(Some(label)) = event else { return; };
                if let Some(encoding) = rustman_application::payloads::PayloadEncoding::from_label(label) {
                    view.change_websocket_authoring(view.realtime.websocket_frame, encoding, window, cx);
                }
            }),
            cx.subscribe(
                &self.sse_url_input,
                move |view,
                      input,
                      event: &gpui_kit::component::input::InputEvent,
                      cx| {
                    if !realtime::draft_sync::accepts_input_event(
                        view.realtime.is_hydrating_inputs,
                        event,
                    ) {
                        return;
                    }
                    view.realtime.store.drafts.sse_url = input.read(cx).value().to_string();
                    view.queue_native_realtime_update(RealtimeMode::Sse, cx);
                    view.schedule_gui_session_save(cx);
                    if input_event_submits(event) {
                        view.toggle_sse_connected(cx);
                    }
                },
            ),
            cx.subscribe(
                &self.sse_event_input,
                move |view,
                      input,
                      event: &gpui_kit::component::input::InputEvent,
                      cx| {
                    if !realtime::draft_sync::accepts_input_event(
                        view.realtime.is_hydrating_inputs,
                        event,
                    ) {
                        return;
                    }
                    view.realtime.store.drafts.sse_event = input.read(cx).value().to_string();
                    view.queue_native_realtime_update(RealtimeMode::Sse, cx);
                    view.schedule_gui_session_save(cx);
                    if input_event_submits(event) {
                        view.toggle_sse_connected(cx);
                    }
                },
            ),
            cx.subscribe(
                &self.socketio_url_input,
                move |view,
                      input,
                      event: &gpui_kit::component::input::InputEvent,
                      cx| {
                    if !realtime::draft_sync::accepts_input_event(
                        view.realtime.is_hydrating_inputs,
                        event,
                    ) {
                        return;
                    }
                    view.realtime.store.drafts.socketio_url = input.read(cx).value().to_string();
                    view.queue_native_realtime_update(RealtimeMode::SocketIo, cx);
                    view.schedule_gui_session_save(cx);
                    if input_event_submits(event) {
                        view.toggle_socketio_connected(cx);
                    }
                },
            ),
            cx.subscribe(
                &self.socketio_path_input,
                move |view,
                      input,
                      event: &gpui_kit::component::input::InputEvent,
                      cx| {
                    if !realtime::draft_sync::accepts_input_event(
                        view.realtime.is_hydrating_inputs,
                        event,
                    ) {
                        return;
                    }
                    view.realtime.store.drafts.socketio_path = input.read(cx).value().to_string();
                    view.queue_native_realtime_update(RealtimeMode::SocketIo, cx);
                    view.schedule_gui_session_save(cx);
                    if input_event_submits(event) {
                        view.toggle_socketio_connected(cx);
                    }
                },
            ),
            cx.subscribe(
                &self.socketio_event_input,
                move |view,
                      input,
                      event: &gpui_kit::component::input::InputEvent,
                      cx| {
                    if !realtime::draft_sync::accepts_input_event(
                        view.realtime.is_hydrating_inputs,
                        event,
                    ) {
                        return;
                    }
                    view.realtime.store.drafts.socketio_event = input.read(cx).value().to_string();
                    view.queue_native_realtime_update(RealtimeMode::SocketIo, cx);
                    view.schedule_gui_session_save(cx);
                },
            ),
            cx.subscribe(&self.socketio.message_type_select, |view, select, event, cx| {
                if view.realtime.is_hydrating_inputs || !matches!(event, gpui_kit::component::select::SelectEvent::Confirm(_)) { return; }
                let Some(encoding) = select.read(cx).selected_value().and_then(|label|
                    rustman_application::payloads::PayloadEncoding::from_label(label)) else { return; };
                if encoding == view.realtime.store.drafts.socketio_encoding { return; }
                view.realtime.payload_file_generation = view.realtime.payload_file_generation.wrapping_add(1);
                view.realtime.store.drafts.socketio_encoding = encoding;
                view.realtime.socketio_message_input.update(cx, |state, cx| state.set_highlighter(
                    if encoding == rustman_application::payloads::PayloadEncoding::Json { "json" } else { "plaintext" }, cx));
                view.queue_native_realtime_update(RealtimeMode::SocketIo, cx);
                cx.notify();
            }),
            cx.subscribe(
                &self.socketio_message_input,
                move |view,
                      input,
                      event: &gpui_kit::component::input::InputEvent,
                      cx| {
                    if !realtime::draft_sync::accepts_input_event(
                        view.realtime.is_hydrating_inputs,
                        event,
                    ) {
                        return;
                    }
                    if matches!(event, gpui_kit::component::input::InputEvent::Change) {
                        view.realtime.payload_file_generation = view.realtime.payload_file_generation.wrapping_add(1);
                    }
                    view.realtime.store.drafts.socketio_message =
                        input.read(cx).value().to_string();
                    view.queue_native_realtime_update(RealtimeMode::SocketIo, cx);
                    view.schedule_gui_session_save(cx);
                    if input_event_uses_send_shortcut(event) {
                        view.execute_send_shortcut(cx);
                    }
                },
            ),
            cx.subscribe(
                &self.socketio.message_type_select,
                |_view,
                 _select: gpui_kit::Entity<SelectState<SearchableVec<LocalizedOption>>>,
                 _event: &gpui_kit::component::select::SelectEvent<SearchableVec<LocalizedOption>>,
                 cx| {
                    cx.notify();
                },
            ),
            cx.subscribe(
                &self.mqtt_url_input,
                move |view,
                      input,
                      event: &gpui_kit::component::input::InputEvent,
                      cx| {
                    if !realtime::draft_sync::accepts_input_event(
                        view.realtime.is_hydrating_inputs,
                        event,
                    ) {
                        return;
                    }
                    view.realtime.store.drafts.mqtt_url = input.read(cx).value().to_string();
                    view.queue_native_realtime_update(RealtimeMode::Mqtt, cx);
                    view.schedule_gui_session_save(cx);
                    if input_event_submits(event) {
                        view.toggle_mqtt_connected(cx);
                    }
                },
            ),
            cx.subscribe(
                &self.mqtt_event_input,
                move |view,
                      input,
                      event: &gpui_kit::component::input::InputEvent,
                      cx| {
                    if !realtime::draft_sync::accepts_input_event(
                        view.realtime.is_hydrating_inputs,
                        event,
                    ) {
                        return;
                    }
                    view.realtime.store.drafts.mqtt_event = input.read(cx).value().to_string();
                    view.queue_native_realtime_update(RealtimeMode::Mqtt, cx);
                    view.schedule_gui_session_save(cx);
                },
            ),
            cx.subscribe(
                &self.mqtt_message_input,
                move |view,
                      input,
                      event: &gpui_kit::component::input::InputEvent,
                      cx| {
                    if !realtime::draft_sync::accepts_input_event(
                        view.realtime.is_hydrating_inputs,
                        event,
                    ) {
                        return;
                    }
                    if matches!(event, gpui_kit::component::input::InputEvent::Change) {
                        view.realtime.payload_file_generation = view.realtime.payload_file_generation.wrapping_add(1);
                    }
                    view.realtime.store.drafts.mqtt_message = input.read(cx).value().to_string();
                    view.queue_native_realtime_update(RealtimeMode::Mqtt, cx);
                    view.schedule_gui_session_save(cx);
                    if input_event_uses_send_shortcut(event) {
                        view.execute_send_shortcut(cx);
                    }
                },
            ),
            cx.subscribe(
                &self.mqtt.message_type_select,
                |view, select, event, cx| {
                    if view.realtime.is_hydrating_inputs || !matches!(event, gpui_kit::component::select::SelectEvent::Confirm(_)) { return; }
                    let Some(encoding) = select.read(cx).selected_value().and_then(|label|
                        rustman_application::payloads::PayloadEncoding::from_label(label)) else { return; };
                    view.realtime.payload_file_generation = view.realtime.payload_file_generation.wrapping_add(1);
                    view.realtime.store.drafts.mqtt_encoding = encoding;
                    view.realtime.mqtt_message_input.update(cx, |state, cx| state.set_highlighter(
                        if encoding == rustman_application::payloads::PayloadEncoding::Json { "json" } else { "plaintext" }, cx));
                    view.queue_native_realtime_update(RealtimeMode::Mqtt, cx);
                    cx.notify();
                },
            ),
            cx.subscribe(
                &self.mqtt_client_id_input,
                move |view,
                      input,
                      event: &gpui_kit::component::input::InputEvent,
                      cx| {
                    if !realtime::draft_sync::accepts_input_event(
                        view.realtime.is_hydrating_inputs,
                        event,
                    ) {
                        return;
                    }
                    view.realtime.store.drafts.mqtt_client_id = input.read(cx).value().to_string();
                    view.queue_native_realtime_update(RealtimeMode::Mqtt, cx);
                    view.schedule_gui_session_save(cx);
                    if input_event_submits(event) {
                        view.toggle_mqtt_connected(cx);
                    }
                },
            ),
            cx.subscribe(
                &self.mqtt_username_input,
                move |view,
                      input,
                      event: &gpui_kit::component::input::InputEvent,
                      cx| {
                    if !realtime::draft_sync::accepts_input_event(
                        view.realtime.is_hydrating_inputs,
                        event,
                    ) {
                        return;
                    }
                    view.realtime.store.drafts.mqtt_username = input.read(cx).value().to_string();
                    view.queue_native_realtime_update(RealtimeMode::Mqtt, cx);
                    view.schedule_gui_session_save(cx);
                },
            ),
            cx.subscribe(
                &self.mqtt_password_input,
                move |view,
                      input,
                      event: &gpui_kit::component::input::InputEvent,
                      cx| {
                    if !realtime::draft_sync::accepts_input_event(
                        view.realtime.is_hydrating_inputs,
                        event,
                    ) {
                        return;
                    }
                    view.realtime.store.drafts.mqtt_password = input.read(cx).value().to_string();
                    view.queue_native_realtime_update(RealtimeMode::Mqtt, cx);
                },
            ),
            cx.subscribe(
                &self.mqtt_keep_alive_input,
                move |view,
                      input,
                      event: &gpui_kit::component::input::InputEvent,
                      cx| {
                    if !realtime::draft_sync::accepts_input_event(
                        view.realtime.is_hydrating_inputs,
                        event,
                    ) {
                        return;
                    }
                    view.realtime.store.drafts.mqtt_keep_alive = input.read(cx).value().to_string();
                    view.queue_native_realtime_update(RealtimeMode::Mqtt, cx);
                    view.schedule_gui_session_save(cx);
                },
            ),
            cx.subscribe(
                &self.mqtt_last_will_topic_input,
                move |view,
                      input,
                      event: &gpui_kit::component::input::InputEvent,
                      cx| {
                    if !realtime::draft_sync::accepts_input_event(
                        view.realtime.is_hydrating_inputs,
                        event,
                    ) {
                        return;
                    }
                    view.realtime.store.drafts.mqtt_last_will_topic =
                        input.read(cx).value().to_string();
                    view.queue_native_realtime_update(RealtimeMode::Mqtt, cx);
                    view.schedule_gui_session_save(cx);
                },
            ),
            cx.subscribe(
                &self.mqtt_last_will_message_input,
                move |view,
                      input,
                      event: &gpui_kit::component::input::InputEvent,
                      cx| {
                    if !realtime::draft_sync::accepts_input_event(
                        view.realtime.is_hydrating_inputs,
                        event,
                    ) {
                        return;
                    }
                    view.realtime.store.drafts.mqtt_last_will_message =
                        input.read(cx).value().to_string();
                    view.queue_native_realtime_update(RealtimeMode::Mqtt, cx);
                    view.schedule_gui_session_save(cx);
                },
            ),
            cx.subscribe(
                &self.mqtt_publish_qos_select,
                move |view,
                      select: gpui_kit::Entity<SelectState<SearchableVec<&'static str>>>,
                      _event: &gpui_kit::component::select::SelectEvent<SearchableVec<&'static str>>,
                      cx| {
                    if view.realtime.is_hydrating_inputs {
                        return;
                    }
                    view.realtime.store.drafts.mqtt_publish_qos =
                        mqtt_qos_from_selected_value(select.read(cx).selected_value().copied());
                    view.queue_native_realtime_update(RealtimeMode::Mqtt, cx);
                    view.schedule_gui_session_save(cx);
                },
            ),
            cx.subscribe(
                &self.mqtt_last_will_qos_select,
                move |view,
                      select: gpui_kit::Entity<SelectState<SearchableVec<&'static str>>>,
                      _event: &gpui_kit::component::select::SelectEvent<SearchableVec<&'static str>>,
                      cx| {
                    if view.realtime.is_hydrating_inputs {
                        return;
                    }
                    view.realtime.store.drafts.mqtt_last_will_qos =
                        mqtt_qos_from_selected_value(select.read(cx).selected_value().copied());
                    view.queue_native_realtime_update(RealtimeMode::Mqtt, cx);
                    view.schedule_gui_session_save(cx);
                },
            ),
            cx.subscribe(
                &self.socketio_auth_type_select,
                move |view,
                      _select: gpui_kit::Entity<SelectState<SearchableVec<&'static str>>>,
                      _event: &gpui_kit::component::select::SelectEvent<SearchableVec<&'static str>>,
                      cx| {
                    if view.realtime.is_hydrating_inputs {
                        return;
                    }
                    if let Some(value) = view
                        .realtime
                        .socketio_auth_type_select
                        .read(cx)
                        .selected_value()
                    {
                        view.realtime.store.drafts.socketio_auth_type = value.to_string();
                        view.queue_native_realtime_update(RealtimeMode::SocketIo, cx);
                        view.schedule_gui_session_save(cx);
                        cx.notify();
                    }
                },
            ),
            cx.subscribe(
                &self.socketio_auth_token_input,
                move |view,
                      input,
                      event: &gpui_kit::component::input::InputEvent,
                      cx| {
                    if !realtime::draft_sync::accepts_input_event(
                        view.realtime.is_hydrating_inputs,
                        event,
                    ) {
                        return;
                    }
                    view.realtime.store.drafts.socketio_auth_token =
                        input.read(cx).value().to_string();
                    view.queue_native_realtime_update(RealtimeMode::SocketIo, cx);
                },
            ),
        ]
    }
}
