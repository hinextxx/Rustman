use crate::gui::i18n::{LocalizedOption, LocalizedPlaceholder as _};
use gpui_kit::component::input::EditorState;
mod bindings;

use super::sockets::SocketViewState;
use crate::gui::views::app_view::{
    mqtt_qos_index, safe_code_editor_placeholder,
    snapshot_sync::select_index_for_value,
    state::{MqttState, RealtimeMode, RealtimeTab, SocketIoState, SseState},
    RustmanAppView, MQTT_QOS_OPTIONS, REALTIME_CONTENT_TYPES,
};
use crate::gui::{
    protocol::ConnectionState,
    realtime::{RealtimeDrafts, RealtimeStore},
    session::GuiSessionData,
};
use gpui_kit::{AppContext, Context, Entity, ScrollHandle, Subscription, Window};
use gpui_kit::component::{
    input::InputState,
    select::{SearchableVec, SelectState},
    IndexPath,
};
use std::collections::VecDeque;

pub(in crate::gui::views::app_view) struct RealtimeState {
    _subscriptions: Vec<Subscription>,
    pub(in crate::gui::views::app_view) traffic_filters: [super::super::traffic_inspection::TrafficFilter; 7],
    pub(in crate::gui::views::app_view) tcp: SocketViewState,
    pub(in crate::gui::views::app_view) udp: SocketViewState,
    pub(in crate::gui::views::app_view) tab: RealtimeTab,
    pub(in crate::gui::views::app_view) mode: RealtimeMode,
    pub(in crate::gui::views::app_view) sse: SseState,
    pub(in crate::gui::views::app_view) socketio: SocketIoState,
    pub(in crate::gui::views::app_view) mqtt: MqttState,
    pub(in crate::gui::views::app_view) store: RealtimeStore,
    pub(in crate::gui::views::app_view) native_request_creation_pending:
        std::collections::HashSet<RealtimeMode>,
    pub(in crate::gui::views::app_view) native_draft_baseline: crate::gui::realtime::RealtimeDrafts,
    pub(in crate::gui::views::app_view) is_hydrating_inputs: bool,
    pub(in crate::gui::views::app_view) native_request_save_pending:
        std::collections::HashSet<RealtimeMode>,
    pub(in crate::gui::views::app_view) payload_file_generation: u64,
    pub(in crate::gui::views::app_view) message_type_select:
        Entity<SelectState<SearchableVec<LocalizedOption>>>,
    pub(in crate::gui::views::app_view) message_encoding_select: Entity<SelectState<SearchableVec<LocalizedOption>>>,
    pub(in crate::gui::views::app_view) websocket_frame: &'static str,
    pub(in crate::gui::views::app_view) websocket_encoding: rustman_application::payloads::PayloadEncoding,
    pub(in crate::gui::views::app_view) websocket_close_code: u16,
    pub(in crate::gui::views::app_view) message_input: Entity<EditorState>,
    pub(in crate::gui::views::app_view) websocket_message_soft_wrap: bool,
    pub(in crate::gui::views::app_view) websocket_log_scroll: ScrollHandle,
    pub(in crate::gui::views::app_view) websocket_log_auto_scroll: bool,
    pub(in crate::gui::views::app_view) websocket_expanded_log_index: Option<usize>,
    pub(in crate::gui::views::app_view) websocket_url_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) sse_url_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) socketio_url_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) socketio_path_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) socketio_event_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) socketio_message_input: Entity<EditorState>,
    pub(in crate::gui::views::app_view) mqtt_url_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) mqtt_event_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) mqtt_message_input: Entity<EditorState>,
    pub(in crate::gui::views::app_view) mqtt_client_id_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) mqtt_username_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) mqtt_password_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) mqtt_keep_alive_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) mqtt_last_will_topic_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) mqtt_last_will_message_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) mqtt_publish_qos_select:
        Entity<SelectState<SearchableVec<&'static str>>>,
    pub(in crate::gui::views::app_view) mqtt_last_will_qos_select:
        Entity<SelectState<SearchableVec<&'static str>>>,
    pub(in crate::gui::views::app_view) sse_event_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) socketio_auth_type_select:
        Entity<SelectState<SearchableVec<&'static str>>>,
    pub(in crate::gui::views::app_view) socketio_auth_token_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) mqtt_sub_inputs: Vec<Entity<InputState>>,
    pub(in crate::gui::views::app_view) mqtt_sub_qos_selects:
        Vec<Entity<SelectState<SearchableVec<&'static str>>>>,
}

impl RealtimeState {
    pub(in crate::gui::views::app_view) fn new(
        persisted_session: &GuiSessionData,
        _window: &mut Window,
        cx: &mut Context<RustmanAppView>,
    ) -> Self {
        let mut store = RealtimeStore::default();
        persisted_session.realtime.apply_to(&mut store.drafts);
        if store.drafts.socketio_auth_type.is_empty() {
            store.drafts.socketio_auth_type = "None".to_string();
        }
        if store.drafts.mqtt_client_id.trim().is_empty() {
            store.drafts.mqtt_client_id = "rustman".to_string();
        }
        store.drafts.normalize_mqtt_log_tabs();

        let message_type_items = vec!["Text", "Binary", "Ping", "Pong", "Close"];
        let message_type_select = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(message_type_items.into_iter().map(LocalizedOption).collect::<Vec<_>>()),
                Some(IndexPath::default().row(0)),
                _window,
                cx,
            )
        });
        let message_encoding_select = cx.new(|cx| SelectState::new(
            SearchableVec::new(["Text", "JSON", "Hex"].map(LocalizedOption).to_vec()), Some(IndexPath::default()), _window, cx));
        let message_input = cx.new(|cx| {
            EditorState::new(_window, cx).language("json")
                .placeholder(safe_code_editor_placeholder("{\n  \"event\": \"ping\"\n}"))
        });
        let websocket_url_input =
            cx.new(|cx| InputState::new(_window, cx).placeholder("wss://echo.websocket.org"));
        let sse_url_input = cx.new(|cx| {
            InputState::new(_window, cx).placeholder("https://events.example.com/stream")
        });
        let socketio_url_input =
            cx.new(|cx| InputState::new(_window, cx).placeholder("https://socket.example.com"));
        let socketio_path_input =
            cx.new(|cx| InputState::new(_window, cx).placeholder("/socket.io"));
        let socketio_event_input =
            cx.new(|cx| InputState::new(_window, cx).placeholder("event/name"));
        let socketio_message_input = cx.new(|cx| {
            EditorState::new(_window, cx).language("json")
                .placeholder(safe_code_editor_placeholder(
                    "{\n  \"message\": \"hello\"\n}",
                ))
        });
        let socketio_message_type_select = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(REALTIME_CONTENT_TYPES.iter().copied().map(LocalizedOption).collect::<Vec<_>>()),
                Some(IndexPath::default().row(0)),
                _window,
                cx,
            )
        });
        let mqtt_url_input =
            cx.new(|cx| InputState::new(_window, cx).placeholder("mqtt://broker.example.com:1883"));
        let mqtt_event_input = cx.new(|cx| InputState::new(_window, cx).placeholder("topic/name"));
        let mqtt_message_input = cx.new(|cx| {
            EditorState::new(_window, cx).language("json")
                .placeholder(safe_code_editor_placeholder("{\n  \"msg\": \"hello\"\n}"))
        });
        let mqtt_message_type_select = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(["JSON", "Text", "Hex"].map(LocalizedOption).to_vec()),
                Some(IndexPath::default().row(0)),
                _window,
                cx,
            )
        });
        let mqtt_client_id_input =
            cx.new(|cx| InputState::new(_window, cx).placeholder("rustman-client"));
        let mqtt_username_input = cx.new(|cx| InputState::new(_window, cx).placeholder(""));
        let mqtt_password_input =
            cx.new(|cx| InputState::new(_window, cx).placeholder("").masked(true));
        let mqtt_keep_alive_input = cx.new(|cx| InputState::new(_window, cx).placeholder("60"));
        let mqtt_last_will_topic_input =
            cx.new(|cx| InputState::new(_window, cx).placeholder("clients/rustman/status"));
        let mqtt_last_will_message_input =
            cx.new(|cx| InputState::new(_window, cx).placeholder("offline"));
        let mqtt_publish_qos_select = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(MQTT_QOS_OPTIONS.to_vec()),
                mqtt_qos_index(store.drafts.mqtt_publish_qos),
                _window,
                cx,
            )
        });
        let mqtt_last_will_qos_select = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(MQTT_QOS_OPTIONS.to_vec()),
                mqtt_qos_index(store.drafts.mqtt_last_will_qos),
                _window,
                cx,
            )
        });
        let sse_event_input = cx.new(|cx| InputState::new(_window, cx).placeholder("updates"));
        let socketio_auth_types = vec!["None", "Bearer Token"];
        let socketio_auth_selected =
            select_index_for_value(&socketio_auth_types, &store.drafts.socketio_auth_type);
        let socketio_auth_type_select = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(socketio_auth_types),
                socketio_auth_selected,
                _window,
                cx,
            )
        });
        let socketio_auth_token_input = cx.new(|cx| {
            InputState::new(_window, cx)
                .localized_placeholder("Token", _window, cx)
                .masked(true)
        });

        for (input, value) in [
            (&sse_url_input, store.drafts.sse_url.clone()),
            (&sse_event_input, store.drafts.sse_event.clone()),
            (&socketio_url_input, store.drafts.socketio_url.clone()),
            (&socketio_path_input, store.drafts.socketio_path.clone()),
            (&socketio_event_input, store.drafts.socketio_event.clone()),
            (&mqtt_url_input, store.drafts.mqtt_url.clone()),
            (&mqtt_event_input, store.drafts.mqtt_event.clone()),
            (&mqtt_client_id_input, store.drafts.mqtt_client_id.clone()),
            (&mqtt_username_input, store.drafts.mqtt_username.clone()),
            (&mqtt_keep_alive_input, store.drafts.mqtt_keep_alive.clone()),
            (
                &mqtt_last_will_topic_input,
                store.drafts.mqtt_last_will_topic.clone(),
            ),
            (
                &mqtt_last_will_message_input,
                store.drafts.mqtt_last_will_message.clone(),
            ),
        ] {
            input.update(cx, |state, cx| {
                state.set_value(value, _window, cx);
            });
        }

        for (editor, value) in [
            (&socketio_message_input, store.drafts.socketio_message.clone()),
            (&mqtt_message_input, store.drafts.mqtt_message.clone()),
        ] {
            editor.update(cx, |state, cx| state.set_value(value, _window, cx));
        }

        // Wire WebSocket message input -> send intent

        // Wire WebSocket message type -> send intent

        let mut state = Self {
            _subscriptions: Vec::new(),
            traffic_filters: std::array::from_fn(|index| super::super::traffic_inspection::TrafficFilter::new(_window, cx)
                .with_byte_display(matches!(index, 3 | 4))),
            tcp: SocketViewState::new(
                false,
                persisted_session.tcp.clone(),
                persisted_session.realtime.tcp_request_id.clone(),
                _window,
                cx,
            ),
            udp: SocketViewState::new(
                true,
                persisted_session.udp.clone(),
                persisted_session.realtime.udp_request_id.clone(),
                _window,
                cx,
            ),
            tab: RealtimeTab::from_index(persisted_session.workspace.realtime_tab),
            mode: RealtimeMode::from_index(persisted_session.workspace.realtime_mode),
            sse: SseState {
                connection_state: ConnectionState::Disconnected,
                logs: VecDeque::new(),
                log_scroll: ScrollHandle::new(),
                log_auto_scroll: true,
            },
            socketio: SocketIoState {
                connection_state: ConnectionState::Disconnected,
                logs: VecDeque::new(),
                log_scroll: ScrollHandle::new(),
                log_auto_scroll: true,
                message_type_select: socketio_message_type_select,
                clear_input_on_send: false,
                message_soft_wrap: true,
            },
            mqtt: MqttState {
                topics: Default::default(),
                topics_request: None,
                connection_generation: 0,
                workflow: Default::default(),
                connection_state: ConnectionState::Disconnected,
                log_tab_index: store.drafts.mqtt_active_log,
                logs: VecDeque::new(),
                log_scroll: ScrollHandle::new(),
                log_auto_scroll: true,
                message_type_select: mqtt_message_type_select,
                clear_input_on_send: false,
                message_soft_wrap: true,
            },
            store,
            native_request_creation_pending: std::collections::HashSet::new(),
            payload_file_generation: 0,
            native_draft_baseline: RealtimeDrafts::default(),
            is_hydrating_inputs: false,
            native_request_save_pending: std::collections::HashSet::new(),
            message_type_select,
            message_encoding_select,
            websocket_frame: "Text",
            websocket_encoding: rustman_application::payloads::PayloadEncoding::Text,
            websocket_close_code: 1000,
            message_input,
            websocket_message_soft_wrap: false,
            websocket_log_scroll: ScrollHandle::new(),
            websocket_log_auto_scroll: true,
            websocket_expanded_log_index: None,
            websocket_url_input,
            sse_url_input,
            socketio_url_input,
            socketio_path_input,
            socketio_event_input,
            socketio_message_input,
            mqtt_url_input,
            mqtt_event_input,
            mqtt_message_input,
            mqtt_client_id_input,
            mqtt_username_input,
            mqtt_password_input,
            mqtt_keep_alive_input,
            mqtt_last_will_topic_input,
            mqtt_last_will_message_input,
            mqtt_publish_qos_select,
            mqtt_last_will_qos_select,
            sse_event_input,
            socketio_auth_type_select,
            socketio_auth_token_input,
            mqtt_sub_inputs: Vec::new(),
            mqtt_sub_qos_selects: Vec::new(),
        };
        state._subscriptions = state.bind_editors(_window, cx);
        state
    }
}
