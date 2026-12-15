use crate::gui::i18n::{LocalizedOption, LocalizedPlaceholder as _};
use gpui_kit::component::input::EditorState;
mod bindings;
mod scroll;

use super::{request, table};
use crate::gui::session::{GuiSessionData, WebSocketProtocolDraft};
use crate::gui::snapshot::{KeyValueItem, DRAFT_REQUEST_ID};
use crate::gui::views::app_view::{
    response_inspection as inspection, response_presentation as presentation,
};
use crate::gui::views::app_view::{
    safe_code_editor_placeholder,
    snapshot_sync::{
        build_key_value_editor_rows, build_key_value_item_editor_rows,
        build_websocket_protocol_editor_rows, select_index_for_value,
    },
    state::{
        KeyValueEditorState, RequestPaneTab, RestResponsePaneTab, RestTabAction,
        WebSocketProtocolEditorState,
    },
    view_state::ViewState,
    RustmanAppView, REST_METHODS,
};
use gpui_kit::{AppContext, Context, Entity, Subscription, Window};
use gpui_kit::component::{
    input::InputState,
    select::{SearchableVec, SelectState},
    table::TableState,
};
use std::collections::HashMap;

pub(in crate::gui::views::app_view) struct RestState {
    pub(in crate::gui::views::app_view) file_generation: u64,
    pub(in crate::gui::views::app_view) file_status: Option<(String, String, String)>,
    pub(in crate::gui::views::app_view) multipart: Option<Entity<TableState<super::multipart::MultipartTable>>>,
    pub(in crate::gui::views::app_view) http_inspection: Option<gpui_kit::WeakEntity<super::session_inspection::InspectionState>>,
    _subscriptions: Vec<Subscription>,
    pub(in crate::gui::views::app_view) row_scroll: scroll::RequestScrollState,
    pub(in crate::gui::views::app_view) request_pane_tab: RequestPaneTab,
    pub(in crate::gui::views::app_view) response_pane_tab: RestResponsePaneTab,
    pub(in crate::gui::views::app_view) response_revision: u64,
    pub(in crate::gui::views::app_view) response_inspection: inspection::ResponseInspection,
    pub(in crate::gui::views::app_view) binary_response: Option<rustman_application::http_execution::HttpBinaryBody>,
    pub(in crate::gui::views::app_view) response_presentation: presentation::ResponsePresentation,
    pub(in crate::gui::views::app_view) active_request_tab_index: usize,
    pub(in crate::gui::views::app_view) active_request_id: String,
    pub(in crate::gui::views::app_view) editor_request_id: String,
    pub(in crate::gui::views::app_view) is_hydrating_editor: bool,
    pub(in crate::gui::views::app_view) tab_action: Option<RestTabAction>,
    pub(in crate::gui::views::app_view) tab_action_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) params_editor: KeyValueEditorState,
    pub(in crate::gui::views::app_view) headers_editor: KeyValueEditorState,
    pub(in crate::gui::views::app_view) body_form_editor: KeyValueEditorState,
    pub(in crate::gui::views::app_view) variables_editor: KeyValueEditorState,
    pub(in crate::gui::views::app_view) request_variables: HashMap<String, Vec<KeyValueItem>>,
    pub(in crate::gui::views::app_view) websocket_protocols_editor: WebSocketProtocolEditorState,
    pub(in crate::gui::views::app_view) websocket_protocols:
        HashMap<String, Vec<WebSocketProtocolDraft>>,
    pub(in crate::gui::views::app_view) response_headers_table:
        Entity<TableState<table::ResponseHeadersTableDelegate>>,
    pub(in crate::gui::views::app_view) response_cookies_table:
        Entity<TableState<table::ResponseHeadersTableDelegate>>,
    pub(in crate::gui::views::app_view) params_bulk_mode: bool,
    pub(in crate::gui::views::app_view) headers_bulk_mode: bool,
    pub(in crate::gui::views::app_view) body_form_bulk_mode: bool,
    pub(in crate::gui::views::app_view) variables_bulk_mode: bool,
    pub(in crate::gui::views::app_view) params_bulk_soft_wrap: bool,
    pub(in crate::gui::views::app_view) headers_bulk_soft_wrap: bool,
    pub(in crate::gui::views::app_view) body_form_bulk_soft_wrap: bool,
    pub(in crate::gui::views::app_view) variables_bulk_soft_wrap: bool,
    pub(in crate::gui::views::app_view) request_settings_open: bool,
    pub(in crate::gui::views::app_view) request_name_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) url_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) url_input_focused: bool,
    pub(in crate::gui::views::app_view) pending_url_input_sync: Option<String>,
    pub(in crate::gui::views::app_view) method_select:
        Entity<SelectState<SearchableVec<&'static str>>>,
    pub(in crate::gui::views::app_view) body_type_select:
        Entity<SelectState<SearchableVec<LocalizedOption>>>,
    pub(in crate::gui::views::app_view) auth_type_select:
        Entity<SelectState<SearchableVec<LocalizedOption>>>,
    pub(in crate::gui::views::app_view) auth_username_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) auth_password_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) auth_bearer_token_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) body_input: Entity<EditorState>,
    pub(in crate::gui::views::app_view) request_timeout_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) params_bulk_input: Entity<EditorState>,
    pub(in crate::gui::views::app_view) headers_bulk_input: Entity<EditorState>,
    pub(in crate::gui::views::app_view) body_form_bulk_input: Entity<EditorState>,
    pub(in crate::gui::views::app_view) variables_bulk_input: Entity<EditorState>,
    pub(in crate::gui::views::app_view) pre_request_script_input: Entity<EditorState>,
    pub(in crate::gui::views::app_view) post_request_script_input: Entity<EditorState>,
    pub(in crate::gui::views::app_view) pre_request_soft_wrap: bool,
    pub(in crate::gui::views::app_view) post_request_soft_wrap: bool,
}

impl RestState {
    pub(in crate::gui::views::app_view) fn new(
        view: &ViewState,
        persisted_session: &GuiSessionData,
        _window: &mut Window,
        cx: &mut Context<RustmanAppView>,
    ) -> Self {
        let active_request_id = DRAFT_REQUEST_ID.to_string();
        let active_request = view
            .request_by_id(&active_request_id)
            .unwrap_or_else(|| &view.requests[0])
            .clone();
        let response_inspection =
            inspection::ResponseInspection::new(inspection::ResponseTarget::Rest, _window, cx);
        let response_rows = table::ResponseHeadersTableDelegate::new(
            view.response
                .headers
                .iter()
                .map(|(k, v)| table::ResponseHeaderRow {
                    key: k.clone(),
                    value: v.clone(),
                })
                .collect(),
        );
        let response_headers_table = cx.new(|cx| TableState::new(response_rows, _window, cx));
        let response_cookie_rows = table::ResponseHeadersTableDelegate::with_labels(
            view.response
                .cookies
                .iter()
                .map(|(k, v)| table::ResponseHeaderRow {
                    key: k.clone(),
                    value: v.clone(),
                })
                .collect(),
            "Cookie",
            "Value",
        );
        let response_cookies_table =
            cx.new(|cx| TableState::new(response_cookie_rows, _window, cx));
        let app = &mut **cx;
        let params_editor = KeyValueEditorState {
            rows: build_key_value_editor_rows(&active_request.params, _window, app),
        };
        let headers_editor = KeyValueEditorState {
            rows: build_key_value_editor_rows(&active_request.headers, _window, app),
        };
        let body_form_editor = KeyValueEditorState {
            rows: build_key_value_editor_rows(
                active_request.body.form_rows().unwrap_or_default(),
                _window,
                app,
            ),
        };
        let variables_editor = KeyValueEditorState {
            rows: build_key_value_item_editor_rows(&[], _window, app),
        };
        let websocket_protocols_editor = WebSocketProtocolEditorState {
            rows: build_websocket_protocol_editor_rows(
                persisted_session
                    .websocket_protocols
                    .get(&active_request_id)
                    .map(Vec::as_slice)
                    .unwrap_or(&[]),
                _window,
                app,
            ),
        };
        let method_items = REST_METHODS.to_vec();
        let method_selected = select_index_for_value(&method_items, &active_request.method);
        let method_select = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(method_items),
                method_selected,
                _window,
                cx,
            )
        });
        let body_type_items = vec![
            "None",
            "Multipart",
            "Form",
            "File",
            "Raw",
            "JSON",
            "XML",
            "HTML",
            "JavaScript",
        ];
        let body_type_selected =
            select_index_for_value(&body_type_items, active_request.body.kind_label());
        let body_type_select = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(body_type_items.into_iter().map(LocalizedOption).collect::<Vec<_>>()),
                body_type_selected,
                _window,
                cx,
            )
        });
        let auth_type_items = vec!["No Auth", "Basic", "Bearer", "API Key", "OAuth 2.0"];
        let auth_selected = select_index_for_value(
            &auth_type_items,
            request::rest_auth_select_value(&active_request.auth),
        );
        let auth_type_select = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(auth_type_items.into_iter().map(LocalizedOption).collect::<Vec<_>>()),
                auth_selected,
                _window,
                cx,
            )
        });

        let url_placeholder = if active_request.url.trim().is_empty() {
            "https://api.example.com".to_string()
        } else {
            active_request.url.clone()
        };
        let request_name_input =
            cx.new(|cx| InputState::new(_window, cx).localized_placeholder("Request name", _window, cx));
        let rest_tab_action_input =
            cx.new(|cx| InputState::new(_window, cx).localized_placeholder("Request name", _window, cx));
        request_name_input.update(cx, |state, cx| {
            state.set_value(active_request.name.clone(), _window, cx);
        });
        let url_input = cx.new(|cx| InputState::new(_window, cx).placeholder(url_placeholder));
        let request_timeout_input = cx.new(|cx| {
            InputState::new(_window, cx)
                .default_value(active_request.settings.timeout_ms.to_string())
                .localized_placeholder("Timeout in milliseconds", _window, cx)
                .validate(|value, _| request::rest_request_timeout_ms(value).is_some())
        });
        let body_placeholder =
            request::rest_body_editor_placeholder(Some(active_request.body.kind_label()));
        let body_input = cx.new(|cx| {
            EditorState::new(_window, cx).language("json")
                .placeholder(body_placeholder)
        });
        let params_bulk_input = cx.new(|cx| {
            EditorState::new(_window, cx).language("http")
                .soft_wrap(false)
                .placeholder(safe_code_editor_placeholder("page: 1\nlimit: 20"))
        });
        let headers_bulk_input = cx.new(|cx| {
            EditorState::new(_window, cx).language("http")
                .soft_wrap(false)
                .placeholder(safe_code_editor_placeholder(
                    "content-type: application/json\nauthorization: Bearer <token>",
                ))
        });
        let body_form_bulk_input = cx.new(|cx| {
            EditorState::new(_window, cx).language("http")
                .soft_wrap(false)
                .placeholder(safe_code_editor_placeholder(
                    "name: Rustman\nfield: value",
                ))
        });
        let variables_bulk_input = cx.new(|cx| {
            EditorState::new(_window, cx).language("http")
                .soft_wrap(false)
                .placeholder(safe_code_editor_placeholder(
                    "base_url: https://api.example.com\ntimeout_ms: 30000",
                ))
        });
        if let Some(body) = active_request.body.text_value() {
            body_input.update(cx, |state, cx| {
                state.set_value(body.to_string(), _window, cx);
            });
        }

        let auth_username_input = cx.new(|cx| InputState::new(_window, cx).localized_placeholder("Username", _window, cx));
        let auth_password_input = cx.new(|cx| {
            InputState::new(_window, cx)
                .localized_placeholder("Password", _window, cx)
                .masked(true)
        });
        let auth_bearer_token_input =
            cx.new(|cx| InputState::new(_window, cx).localized_placeholder("Token", _window, cx));

        // Init auth inputs from active request.
        match &active_request.auth {
            crate::gui::snapshot::AuthorizationItem::OAuth(_)
            | crate::gui::snapshot::AuthorizationItem::ApiKey(_)
            | crate::gui::snapshot::AuthorizationItem::None => {}
            crate::gui::snapshot::AuthorizationItem::Basic { username, password } => {
                auth_username_input.update(cx, |state, cx| {
                    state.set_value(username.clone(), _window, cx);
                });
                auth_password_input.update(cx, |state, cx| {
                    state.set_value(password.clone(), _window, cx);
                });
            }
            crate::gui::snapshot::AuthorizationItem::Bearer { token } => {
                auth_bearer_token_input.update(cx, |state, cx| {
                    state.set_value(token.clone(), _window, cx);
                });
            }
        }

        let pre_request_script_input = cx.new(|cx| {
            EditorState::new(_window, cx).language("javascript")
                .soft_wrap(true)
                .localized_placeholder("// Pre-request script (JavaScript)", _window, cx)
        });
        pre_request_script_input.update(cx, |state, cx| {
            state.set_value(active_request.pre_request_script.clone(), _window, cx);
        });

        let post_request_script_input = cx.new(|cx| {
            EditorState::new(_window, cx).language("javascript")
                .soft_wrap(true)
                .localized_placeholder("// Post-request script (JavaScript)", _window, cx)
        });
        post_request_script_input.update(cx, |state, cx| {
            state.set_value(active_request.post_request_script.clone(), _window, cx);
        });

        let mut state = Self {
            file_generation: 0,
            file_status: None,
            multipart: None,
            http_inspection: None,
            _subscriptions: Vec::new(),
            row_scroll: Default::default(),
            request_pane_tab: RequestPaneTab::from_index(
                persisted_session.workspace.request_pane_tab,
            ),
            response_pane_tab: RestResponsePaneTab::from_index(
                persisted_session.workspace.response_pane_tab,
            ),
            response_revision: 0,
            response_inspection,
            binary_response: None,
            response_presentation: presentation::ResponsePresentation::default(),
            active_request_tab_index: 0,
            editor_request_id: active_request_id.clone(),
            active_request_id,
            is_hydrating_editor: false,
            tab_action: None,
            tab_action_input: rest_tab_action_input,
            params_editor,
            headers_editor,
            body_form_editor,
            variables_editor,
            request_variables: persisted_session.rest_variables.clone(),
            websocket_protocols_editor,
            websocket_protocols: persisted_session.websocket_protocols.clone(),
            response_headers_table,
            response_cookies_table,
            params_bulk_mode: false,
            headers_bulk_mode: false,
            body_form_bulk_mode: false,
            variables_bulk_mode: false,
            params_bulk_soft_wrap: false,
            headers_bulk_soft_wrap: false,
            body_form_bulk_soft_wrap: false,
            variables_bulk_soft_wrap: false,
            request_settings_open: false,
            request_name_input,
            url_input,
            url_input_focused: false,
            pending_url_input_sync: None,
            method_select,
            body_type_select,
            auth_type_select,
            auth_username_input,
            auth_password_input,
            auth_bearer_token_input,
            body_input,
            request_timeout_input,
            params_bulk_input,
            headers_bulk_input,
            body_form_bulk_input,
            variables_bulk_input,
            pre_request_script_input,
            post_request_script_input,
            pre_request_soft_wrap: true,
            post_request_soft_wrap: true,
        };
        state._subscriptions = state.bind_editors(_window, cx);
        state
    }
}
