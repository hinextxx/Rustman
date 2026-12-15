use super::super::RealtimeMode;
use crate::gui::realtime::RealtimeDrafts;
use gpui_kit::component::input::InputEvent;

pub(in crate::gui::views::app_view) fn accepts_input_event(
    hydrating: bool,
    event: &InputEvent,
) -> bool {
    !hydrating && !matches!(event, InputEvent::Focus)
}

fn merge_field<T: Clone + PartialEq>(local: &mut T, previous: &T, incoming: &T, force: bool) {
    if force || local == previous {
        *local = incoming.clone();
    }
}

/// Preserve newer local edits while ordered controller snapshots catch up.
/// Request switches replace the entire protocol draft, including empty fields.
pub(in crate::gui::views::app_view) fn merge_snapshot(
    mode: RealtimeMode,
    local: &mut RealtimeDrafts,
    previous: &RealtimeDrafts,
    incoming: &RealtimeDrafts,
) -> bool {
    macro_rules! merge {
        ($id:ident; $($field:ident),+ $(,)?) => {{
            let force = previous.$id != incoming.$id;
            local.$id = incoming.$id.clone();
            $(merge_field(&mut local.$field, &previous.$field, &incoming.$field, force);)+
            force
        }};
    }
    let force = match mode {
        RealtimeMode::Sse => merge!(sse_request_id; sse_url, sse_event),
        RealtimeMode::SocketIo => merge!(socketio_request_id;
            socketio_url, socketio_path, socketio_event, socketio_message, socketio_encoding, socketio_attachments,
            socketio_request_ack,
            socketio_auth_enabled, socketio_auth_type, socketio_auth_token),
        RealtimeMode::Mqtt => merge!(mqtt_request_id;
            mqtt_url, mqtt_client_id, mqtt_username, mqtt_password, mqtt_keep_alive,
            mqtt_clean_session, mqtt_last_will_topic, mqtt_last_will_message,
            mqtt_last_will_qos, mqtt_last_will_retain, mqtt_event, mqtt_message,
            mqtt_encoding, mqtt_publish_qos, mqtt_publish_retain, mqtt_subscriptions),
        RealtimeMode::Redis | RealtimeMode::Nats | RealtimeMode::Serial | RealtimeMode::Coap | RealtimeMode::WebSocket | RealtimeMode::Tcp | RealtimeMode::Udp => false,
    };
    if mode == RealtimeMode::Mqtt {
        local.mqtt_active_sub = local
            .mqtt_active_sub
            .min(local.mqtt_subscriptions.len().saturating_sub(1));
    }
    force
}
