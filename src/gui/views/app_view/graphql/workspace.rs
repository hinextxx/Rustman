use crate::gui::i18n::LocalizedPlaceholder as _;
use gpui_kit::component::input::EditorState;
mod bindings;

use crate::gui::views::app_view::{
    graphql::{graphql_operation_selection_index, parse_graphql_operations},
    response_inspection::{ResponseInspection, ResponseTarget},
    response_presentation::ResponsePresentation,
    rest, safe_code_editor_placeholder,
    snapshot_sync::{build_key_value_item_editor_rows, select_index_for_value},
    state::{
        GraphqlDraftRuntime, GraphqlOperation, GraphqlOperationKind, GraphqlResponsePaneTab,
        GraphqlTab, GraphqlTabAction, KeyValueEditorState, RealtimeLogEntry,
    },
    view_state::ViewResponse,
    RustmanAppView,
};
use crate::gui::{
    protocol::ConnectionState,
    session::{GraphqlDraft, GuiSessionData},
    snapshot::KeyValueItem,
};
use gpui_kit::{AppContext, Context, Entity, ScrollHandle, Subscription, Window};
use gpui_kit::component::{
    input::InputState,
    select::{SearchableVec, SelectState},
    table::TableState,
    IndexPath,
};
use std::collections::VecDeque;

pub(in crate::gui::views::app_view) struct GraphqlState {
    _subscriptions: Vec<Subscription>,
    pub(in crate::gui::views::app_view) input_hydration_generation: u64,
    pub(in crate::gui::views::app_view) is_hydrating_inputs: bool,
    pub(in crate::gui::views::app_view) native_request_creation_pending: bool,
    pub(in crate::gui::views::app_view) native_request_save_pending: bool,
    pub(in crate::gui::views::app_view) drafts: Vec<GraphqlDraft>,
    pub(in crate::gui::views::app_view) draft_runtime: Vec<GraphqlDraftRuntime>,
    pub(in crate::gui::views::app_view) active_draft_index: usize,
    pub(in crate::gui::views::app_view) tab_action: Option<GraphqlTabAction>,
    pub(in crate::gui::views::app_view) tab_action_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) tab: GraphqlTab,
    pub(in crate::gui::views::app_view) response_tab: GraphqlResponsePaneTab,
    pub(in crate::gui::views::app_view) connection_state: ConnectionState,
    pub(in crate::gui::views::app_view) is_operation_pending: bool,
    pub(in crate::gui::views::app_view) active_operation_kind: Option<GraphqlOperationKind>,
    pub(in crate::gui::views::app_view) response: ViewResponse,
    pub(in crate::gui::views::app_view) response_revision: u64,
    pub(in crate::gui::views::app_view) response_presentation: ResponsePresentation,
    pub(in crate::gui::views::app_view) response_inspection: ResponseInspection,
    pub(in crate::gui::views::app_view) schema: Option<serde_json::Value>,
    pub(in crate::gui::views::app_view) schema_presentation: super::super::graphql_schema::GraphqlSchemaCache,
    pub(in crate::gui::views::app_view) schema_lifecycle: super::super::schema_lifecycle::SchemaLifecycle,
    pub(in crate::gui::views::app_view) schema_panel_open: bool,
    pub(in crate::gui::views::app_view) schema_selected_type: Option<String>,
    pub(in crate::gui::views::app_view) schema_search_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) schema_list_scroll: ScrollHandle,
    pub(in crate::gui::views::app_view) subscription_logs: VecDeque<RealtimeLogEntry>,
    pub(in crate::gui::views::app_view) subscription_log_scroll: ScrollHandle,
    pub(in crate::gui::views::app_view) subscription_log_auto_scroll: bool,
    pub(in crate::gui::views::app_view) operations: Vec<GraphqlOperation>,
    pub(in crate::gui::views::app_view) operation_parse_error: Option<String>,
    pub(in crate::gui::views::app_view) auth_enabled: bool,
    pub(in crate::gui::views::app_view) query_soft_wrap: bool,
    pub(in crate::gui::views::app_view) variables_soft_wrap: bool,
    pub(in crate::gui::views::app_view) headers_bulk_mode: bool,
    pub(in crate::gui::views::app_view) headers_bulk_soft_wrap: bool,
    pub(in crate::gui::views::app_view) url_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) query_input: Entity<EditorState>,
    pub(in crate::gui::views::app_view) variables_input: Entity<EditorState>,
    pub(in crate::gui::views::app_view) headers_bulk_input: Entity<EditorState>,
    pub(in crate::gui::views::app_view) operation_select:
        Entity<SelectState<SearchableVec<String>>>,
    pub(in crate::gui::views::app_view) auth_type_select:
        Entity<SelectState<SearchableVec<&'static str>>>,
    pub(in crate::gui::views::app_view) auth_username_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) auth_password_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) auth_token_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) headers_editor: KeyValueEditorState,
    pub(in crate::gui::views::app_view) request_headers: Vec<KeyValueItem>,
    pub(in crate::gui::views::app_view) computed_headers_table:
        Entity<TableState<rest::table::ResponseHeadersTableDelegate>>,
    pub(in crate::gui::views::app_view) response_headers_table:
        Entity<TableState<rest::table::ResponseHeadersTableDelegate>>,
}

impl GraphqlState {
    pub(in crate::gui::views::app_view) fn replace_schema(&mut self, schema: Option<serde_json::Value>) {
        self.schema_presentation.replace(schema.as_ref());
        self.schema = schema;
    }

    pub(in crate::gui::views::app_view) fn new(
        persisted_session: &GuiSessionData,
        _window: &mut Window,
        cx: &mut Context<RustmanAppView>,
    ) -> Self {
        let (graphql_drafts, active_graphql_index) = persisted_session.graphql.runtime_drafts();
        let active_graphql_draft = graphql_drafts[active_graphql_index].clone();
        let graphql_request_headers = active_graphql_draft
            .headers
            .iter()
            .map(|header| KeyValueItem {
                key: header.key.clone(),
                value: header.value.clone(),
                enabled: header.enabled,
            })
            .collect::<Vec<_>>();
        let graphql_headers_editor_rows =
            build_key_value_item_editor_rows(&graphql_request_headers, _window, cx);

        let graphql_url_input = cx
            .new(|cx| InputState::new(_window, cx).placeholder("https://api.example.com/graphql"));
        let graphql_tab_action_input =
            cx.new(|cx| InputState::new(_window, cx).localized_placeholder("Request name", _window, cx));
        let graphql_auth_type_items = vec!["Basic", "Bearer Token", "API Key", "None"];
        let graphql_auth_selected =
            select_index_for_value(&graphql_auth_type_items, &active_graphql_draft.auth_type);
        let graphql_auth_type_select = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(graphql_auth_type_items),
                graphql_auth_selected.or_else(|| Some(IndexPath::default().row(3))),
                _window,
                cx,
            )
        });
        let graphql_auth_username_input =
            cx.new(|cx| InputState::new(_window, cx).localized_placeholder("Username", _window, cx));
        let graphql_auth_password_input = cx.new(|cx| {
            InputState::new(_window, cx)
                .localized_placeholder("Password", _window, cx)
                .masked(true)
        });
        let graphql_auth_token_input =
            cx.new(|cx| InputState::new(_window, cx).placeholder("$token"));
        let graphql_query_input = cx.new(|cx| {
            EditorState::new(_window, cx).language("graphql")
                .soft_wrap(false)
                .placeholder(safe_code_editor_placeholder(
                    "query GetUser($id: ID!) {\n  user(id: $id) {\n    id\n    name\n    email\n  }\n}",
                ))
        });
        let graphql_variables_input = cx.new(|cx| {
            EditorState::new(_window, cx).language("json")
                .soft_wrap(false)
                .placeholder(safe_code_editor_placeholder("{\n  \"id\": \"user_123\"\n}"))
        });
        let graphql_headers_bulk_input = cx.new(|cx| {
            EditorState::new(_window, cx).language("http")
                .soft_wrap(false)
                .placeholder(safe_code_editor_placeholder(
                    "authorization: Bearer <token>\nx-api-key: demo-key",
                ))
        });
        let graphql_schema_search_input =
            cx.new(|cx| InputState::new(_window, cx).localized_placeholder("Search schema", _window, cx));
        graphql_url_input.update(cx, |state, cx| {
            state.set_value(active_graphql_draft.url.clone(), _window, cx);
        });
        graphql_query_input.update(cx, |state, cx| {
            state.set_value(active_graphql_draft.query.clone(), _window, cx);
        });
        graphql_variables_input.update(cx, |state, cx| {
            state.set_value(active_graphql_draft.variables.clone(), _window, cx);
        });
        let (graphql_operations, graphql_operation_parse_error) =
            match parse_graphql_operations(&active_graphql_draft.query) {
                Ok(operations) => (operations, None),
                Err(error) => (Vec::new(), Some(error)),
            };
        let graphql_operation_selected = graphql_operation_selection_index(
            &graphql_operations,
            &active_graphql_draft.operation_name,
        );
        let graphql_operation_labels = graphql_operations
            .iter()
            .map(GraphqlOperation::label)
            .collect::<Vec<_>>();
        let graphql_operation_select = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(graphql_operation_labels),
                graphql_operation_selected,
                _window,
                cx,
            )
        });
        graphql_auth_username_input.update(cx, |state, cx| {
            state.set_value(active_graphql_draft.auth_username.clone(), _window, cx);
        });
        let graphql_computed_rows = rest::table::ResponseHeadersTableDelegate::new(vec![]);
        let graphql_computed_headers_table =
            cx.new(|cx| TableState::new(graphql_computed_rows, _window, cx));
        let graphql_response_rows = rest::table::ResponseHeadersTableDelegate::new(vec![]);
        let graphql_response_headers_table =
            cx.new(|cx| TableState::new(graphql_response_rows, _window, cx));

        let mut state = Self {
            _subscriptions: Vec::new(),
            input_hydration_generation: 0,
            is_hydrating_inputs: false,
            native_request_creation_pending: false,
            native_request_save_pending: false,
            tab: GraphqlTab::from_index(persisted_session.workspace.graphql_tab),
            response_tab: GraphqlResponsePaneTab::from_index(
                persisted_session.workspace.graphql_response_tab,
            ),
            connection_state: ConnectionState::Disconnected,
            is_operation_pending: false,
            active_operation_kind: None,
            response: ViewResponse::default(),
            response_revision: 0,
            response_presentation: ResponsePresentation::default(),
            response_inspection: ResponseInspection::new(ResponseTarget::Graphql, _window, cx),
            schema: None,
            schema_presentation: Default::default(),
            schema_lifecycle: Default::default(),
            schema_panel_open: false,
            schema_selected_type: None,
            schema_search_input: graphql_schema_search_input,
            schema_list_scroll: ScrollHandle::new(),
            subscription_logs: VecDeque::new(),
            subscription_log_scroll: ScrollHandle::new(),
            subscription_log_auto_scroll: true,
            operations: graphql_operations,
            operation_parse_error: graphql_operation_parse_error,
            draft_runtime: vec![GraphqlDraftRuntime::default(); graphql_drafts.len()],
            drafts: graphql_drafts,
            active_draft_index: active_graphql_index,
            tab_action: None,
            tab_action_input: graphql_tab_action_input,
            auth_enabled: active_graphql_draft.auth_enabled,
            query_soft_wrap: false,
            variables_soft_wrap: false,
            headers_bulk_mode: false,
            headers_bulk_soft_wrap: false,
            url_input: graphql_url_input,
            query_input: graphql_query_input,
            variables_input: graphql_variables_input,
            headers_bulk_input: graphql_headers_bulk_input,
            operation_select: graphql_operation_select,
            auth_type_select: graphql_auth_type_select,
            auth_username_input: graphql_auth_username_input,
            auth_password_input: graphql_auth_password_input,
            auth_token_input: graphql_auth_token_input,
            headers_editor: KeyValueEditorState {
                rows: graphql_headers_editor_rows,
            },
            request_headers: graphql_request_headers,
            computed_headers_table: graphql_computed_headers_table,
            response_headers_table: graphql_response_headers_table,
        };
        state._subscriptions = state.bind_editors(_window, cx);
        state
    }
}
