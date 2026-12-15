use super::GraphqlState;
use crate::gui::views::app_view::{
    input_event_submits, input_event_uses_send_shortcut, RustmanAppView,
};
use gpui_kit::{Context, Subscription, Window};
use gpui_kit::component::{
    select::{SearchableVec, SelectState},
};

impl GraphqlState {
    pub(super) fn bind_editors(
        &self,
        _window: &mut Window,
        cx: &mut Context<RustmanAppView>,
    ) -> Vec<Subscription> {
        vec![
            cx.subscribe(
                &self.url_input,
                move |view,
                      _input,
                      event: &gpui_kit::component::input::InputEvent,
                      cx| {
                    if matches!(event, gpui_kit::component::input::InputEvent::Change) {
                        if !view.graphql.is_hydrating_inputs { view.graphql.schema_lifecycle.invalidate(); }
                        view.queue_active_graphql_update(cx);
                    }
                    view.schedule_gui_session_save(cx);
                    if input_event_submits(event) {
                        view.toggle_graphql_connected(cx);
                    }
                },
            ),
            cx.subscribe_in(
                &self.query_input,
                _window,
                move |view,
                      _input,
                      event: &gpui_kit::component::input::InputEvent,
                      window,
                      cx| {
                    if view.graphql.is_hydrating_inputs { return; }
                    let preferred_name = view.selected_graphql_operation_name(cx);
                    view.sync_graphql_operations(&preferred_name, window, cx);
                    if matches!(event, gpui_kit::component::input::InputEvent::Change) {
                        view.queue_active_graphql_update(cx);
                    }
                    view.schedule_gui_session_save(cx);
                    if input_event_uses_send_shortcut(event) {
                        view.execute_send_shortcut(cx);
                    }
                    cx.notify();
                },
            ),
            cx.subscribe(
                &self.operation_select,
                move |view,
                      _select: gpui_kit::Entity<SelectState<SearchableVec<String>>>,
                      _event: &gpui_kit::component::select::SelectEvent<SearchableVec<String>>,
                      cx| {
                    view.queue_active_graphql_update(cx);
                    view.schedule_gui_session_save(cx);
                    cx.notify();
                },
            ),
            cx.subscribe(
                &self.variables_input,
                move |view,
                      _input,
                      event: &gpui_kit::component::input::InputEvent,
                      cx| {
                    if matches!(event, gpui_kit::component::input::InputEvent::Change) {
                        view.queue_active_graphql_update(cx);
                    }
                    view.schedule_gui_session_save(cx);
                    if input_event_uses_send_shortcut(event) {
                        view.execute_send_shortcut(cx);
                    }
                    cx.notify();
                },
            ),
            cx.subscribe(
                &self.schema_search_input,
                |_view, _input, _event: &gpui_kit::component::input::InputEvent, cx| {
                    cx.notify();
                },
            ),
            cx.subscribe_in(
                &self.headers_bulk_input,
                _window,
                move |view,
                      input,
                      event: &gpui_kit::component::input::InputEvent,
                      window,
                      cx| {
                    if matches!(event, gpui_kit::component::input::InputEvent::Change)
                        && !view.graphql.is_hydrating_inputs
                        && view.graphql.headers_bulk_mode
                    {
                        let value = input.read(cx).value().to_string();
                        view.apply_graphql_headers_bulk_value(value, window, cx);
                    }
                    if input_event_uses_send_shortcut(event) {
                        view.execute_send_shortcut(cx);
                    }
                },
            ),
            cx.subscribe(
                &self.auth_type_select,
                move |view,
                      _select: gpui_kit::Entity<SelectState<SearchableVec<&'static str>>>,
                      _event: &gpui_kit::component::select::SelectEvent<SearchableVec<&'static str>>,
                      cx| {
                    view.sync_graphql_tables(cx);
                    if !view.graphql.is_hydrating_inputs { view.graphql.schema_lifecycle.invalidate(); }
                    view.queue_active_graphql_update(cx);
                    view.schedule_gui_session_save(cx);
                    cx.notify();
                },
            ),
            cx.subscribe(
                &self.auth_username_input,
                move |view,
                      _input,
                      event: &gpui_kit::component::input::InputEvent,
                      cx| {
                    view.sync_graphql_tables(cx);
                    if matches!(event, gpui_kit::component::input::InputEvent::Change) {
                        if !view.graphql.is_hydrating_inputs { view.graphql.schema_lifecycle.invalidate(); }
                    view.queue_active_graphql_update(cx);
                    }
                    view.schedule_gui_session_save(cx);
                    cx.notify();
                },
            ),
            cx.subscribe(
                &self.auth_password_input,
                move |view,
                      _input,
                      event: &gpui_kit::component::input::InputEvent,
                      cx| {
                    view.sync_graphql_tables(cx);
                    if matches!(event, gpui_kit::component::input::InputEvent::Change) {
                        if !view.graphql.is_hydrating_inputs { view.graphql.schema_lifecycle.invalidate(); }
                    view.queue_active_graphql_update(cx);
                    }
                    cx.notify();
                },
            ),
            cx.subscribe(
                &self.auth_token_input,
                move |view,
                      _input,
                      event: &gpui_kit::component::input::InputEvent,
                      cx| {
                    view.sync_graphql_tables(cx);
                    if matches!(event, gpui_kit::component::input::InputEvent::Change) {
                        if !view.graphql.is_hydrating_inputs { view.graphql.schema_lifecycle.invalidate(); }
                    view.queue_active_graphql_update(cx);
                    }
                    cx.notify();
                },
            ),
        ]
    }
}
