use crate::gui::i18n::LocalizedOption;
use super::RestState;
use crate::gui::intent::GuiIntent;
use crate::gui::views::app_view::{
    consume_programmatic_input_change, input_event_submits, input_event_uses_send_shortcut,
    rest::request, state::KeyValueKind, RustmanAppView, REST_METHODS,
};
use gpui_kit::{Context, Subscription, Window};
use gpui_kit::component::{
    select::{SearchableVec, SelectState},
};

impl RestState {
    pub(super) fn bind_editors(
        &self,
        _window: &mut Window,
        cx: &mut Context<RustmanAppView>,
    ) -> Vec<Subscription> {
        vec![
            cx.subscribe(
                &self.request_name_input,
                move |view,
                      input,
                      event: &gpui_kit::component::input::InputEvent,
                      cx| {
                    if view.rest.is_hydrating_editor {
                        return;
                    }
                    if !matches!(event, gpui_kit::component::input::InputEvent::Change) {
                        return;
                    }
                    let name = input.read(cx).value().to_string();
                    view.queue_gui_intent(
                        GuiIntent::SetRequestName {
                            request_id: view.rest.active_request_id.clone(),
                            name,
                        },
                        cx,
                    );
                },
            ),
            cx.subscribe(
                &self.request_timeout_input,
                move |view,
                      input,
                      event: &gpui_kit::component::input::InputEvent,
                      cx| {
                    if view.rest.is_hydrating_editor {
                        return;
                    }
                    if !matches!(event, gpui_kit::component::input::InputEvent::Change) {
                        return;
                    }
                    view.set_rest_request_timeout(input.read(cx).value().as_ref(), cx);
                },
            ),
            cx.subscribe_in(
                &self.params_bulk_input,
                _window,
                move |view,
                      input,
                      event: &gpui_kit::component::input::InputEvent,
                      window,
                      cx| {
                    if matches!(event, gpui_kit::component::input::InputEvent::Change)
                        && !view.rest.is_hydrating_editor
                        && view.rest.params_bulk_mode
                    {
                        view.apply_rest_bulk_value(
                            KeyValueKind::Params,
                            input.read(cx).value().to_string(),
                            window,
                            cx,
                        );
                    }
                    if input_event_uses_send_shortcut(event) {
                        view.execute_send_shortcut(cx);
                    }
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
                        && !view.rest.is_hydrating_editor
                        && view.rest.headers_bulk_mode
                    {
                        view.apply_rest_bulk_value(
                            KeyValueKind::Headers,
                            input.read(cx).value().to_string(),
                            window,
                            cx,
                        );
                    }
                    if input_event_uses_send_shortcut(event) {
                        view.execute_send_shortcut(cx);
                    }
                },
            ),
            cx.subscribe_in(
                &self.body_form_bulk_input,
                _window,
                move |view,
                      input,
                      event: &gpui_kit::component::input::InputEvent,
                      window,
                      cx| {
                    if matches!(event, gpui_kit::component::input::InputEvent::Change)
                        && !view.rest.is_hydrating_editor
                        && view.rest.body_form_bulk_mode
                    {
                        view.apply_rest_bulk_value(
                            KeyValueKind::BodyForm,
                            input.read(cx).value().to_string(),
                            window,
                            cx,
                        );
                    }
                    if input_event_uses_send_shortcut(event) {
                        view.execute_send_shortcut(cx);
                    }
                },
            ),
            cx.subscribe_in(
                &self.variables_bulk_input,
                _window,
                move |view,
                      input,
                      event: &gpui_kit::component::input::InputEvent,
                      window,
                      cx| {
                    if matches!(event, gpui_kit::component::input::InputEvent::Change)
                        && !view.rest.is_hydrating_editor
                        && view.rest.variables_bulk_mode
                    {
                        view.apply_rest_bulk_value(
                            KeyValueKind::Variables,
                            input.read(cx).value().to_string(),
                            window,
                            cx,
                        );
                    }
                    if input_event_uses_send_shortcut(event) {
                        view.execute_send_shortcut(cx);
                    }
                },
            ),
            cx.subscribe(
                &self.url_input,
                move |view,
                      input,
                      event: &gpui_kit::component::input::InputEvent,
                      cx| {
                    if view.rest.is_hydrating_editor {
                        return;
                    }
                    match event {
                        gpui_kit::component::input::InputEvent::Focus => {
                            view.rest.url_input_focused = true;
                        }
                        gpui_kit::component::input::InputEvent::Blur => {
                            view.rest.url_input_focused = false;
                            view.queue_gui_intent(
                                GuiIntent::SetRequestUrl {
                                    request_id: view.rest.active_request_id.clone(),
                                    url: input.read(cx).value().to_string(),
                                },
                                cx,
                            );
                        }
                        gpui_kit::component::input::InputEvent::Change => {
                            let value = input.read(cx).value().to_string();
                            if consume_programmatic_input_change(
                                &mut view.rest.pending_url_input_sync,
                                &value,
                            ) {
                                return;
                            }
                            view.queue_gui_intent(
                                GuiIntent::SetRequestUrl {
                                    request_id: view.rest.active_request_id.clone(),
                                    url: value,
                                },
                                cx,
                            );
                        }
                        event if input_event_submits(event) => {
                            view.send_active_rest_request(cx);
                        }
                        _ => {}
                    }
                },
            ),
            cx.subscribe(
                &self.method_select,
                move |view,
                      select: gpui_kit::Entity<SelectState<SearchableVec<&'static str>>>,
                      _event: &gpui_kit::component::select::SelectEvent<SearchableVec<&'static str>>,
                      cx| {
                    let Some(method) = select.read(cx).selected_value().copied() else {
                        return;
                    };
                    if REST_METHODS.contains(&method) {
                        view.queue_gui_intent(
                            GuiIntent::SetRequestMethod {
                                request_id: view.rest.active_request_id.clone(),
                                method: method.to_string(),
                            },
                            cx,
                        );
                    }
                },
            ),
            cx.subscribe(
                &self.body_input,
                move |view,
                      _input,
                      event: &gpui_kit::component::input::InputEvent,
                      cx| {
                    if view.rest.is_hydrating_editor {
                        return;
                    }
                    if matches!(event, gpui_kit::component::input::InputEvent::Change) {
                        // A -> B -> A is still a new edit; reject earlier file callbacks.
                        view.rest.file_generation = view.rest.file_generation.wrapping_add(1);
                        view.rest.file_status = None;
                        let kind = view.current_rest_body(cx);
                        view.queue_gui_intent(
                            view.rest_body_update_intent(kind, cx),
                            cx,
                        );
                    }
                    if input_event_uses_send_shortcut(event) {
                        view.execute_send_shortcut(cx);
                    }
                },
            ),
            cx.subscribe_in(
                &self.body_type_select,
                _window,
                move |view,
                      _select: &gpui_kit::Entity<SelectState<SearchableVec<LocalizedOption>>>,
                      _event: &gpui_kit::component::select::SelectEvent<SearchableVec<LocalizedOption>>,
                      window,
                      cx| {
                    if view.rest.is_hydrating_editor { return; }
                    view.rest.file_generation = view.rest.file_generation.wrapping_add(1);
                    view.rest.file_status = None;
                    let selected = view
                        .rest
                        .body_type_select
                        .read(cx)
                        .selected_value()
                        .copied();
                    view.rest.body_input.update(cx, |state, cx| {
                        state.set_placeholder(
                            request::rest_body_editor_placeholder(selected),
                            window,
                            cx,
                        );
                    });
                    if selected == Some("Multipart") && view.rest.multipart.is_none() {
                        view.reset_multipart(Vec::new(), cx);
                    }
                    let kind = view.current_rest_body(cx);
                    view.queue_gui_intent(
                        view.rest_body_update_intent(kind, cx),
                        cx,
                    );
                },
            ),
            cx.subscribe(
                &self.auth_type_select,
                move |view,
                      _select: gpui_kit::Entity<SelectState<SearchableVec<LocalizedOption>>>,
                      _event: &gpui_kit::component::select::SelectEvent<SearchableVec<LocalizedOption>>,
                      cx| {
                    if view.rest.is_hydrating_editor {
                        return;
                    }
                    // Select emits confirmation even for the current value; preserve session references.
                    if !request::rest_auth_selection_changed(
                        view.rest
                            .auth_type_select
                            .read(cx)
                            .selected_value()
                            .copied(),
                        &view.active_request().auth,
                    ) {
                        return;
                    }
                    let auth = request::rest_auth_from_editor(
                        view.rest
                            .auth_type_select
                            .read(cx)
                            .selected_value()
                            .copied(),
                        view.rest.auth_username_input.read(cx).value().as_ref(),
                        view.rest.auth_password_input.read(cx).value().as_ref(),
                        view.rest.auth_bearer_token_input.read(cx).value().as_ref(),
                    );
                    view.queue_gui_intent(
                        GuiIntent::SetRequestAuth {
                            request_id: view.rest.active_request_id.clone(),
                            auth,
                        },
                        cx,
                    );
                },
            ),
            cx.subscribe(
                &self.auth_username_input,
                move |view,
                      _input,
                      event: &gpui_kit::component::input::InputEvent,
                      cx| {
                    if view.rest.is_hydrating_editor {
                        return;
                    }
                    if !matches!(event, gpui_kit::component::input::InputEvent::Change) {
                        return;
                    }
                    let Some(value) = view.rest.auth_type_select.read(cx).selected_value() else {
                        return;
                    };
                    if *value != "Basic" {
                        return;
                    }
                    let auth = request::rest_auth_from_editor(
                        Some("Basic"),
                        view.rest.auth_username_input.read(cx).value().as_ref(),
                        view.rest.auth_password_input.read(cx).value().as_ref(),
                        view.rest.auth_bearer_token_input.read(cx).value().as_ref(),
                    );
                    view.queue_gui_intent(
                        GuiIntent::SetRequestAuth {
                            request_id: view.rest.active_request_id.clone(),
                            auth,
                        },
                        cx,
                    );
                },
            ),
            cx.subscribe(
                &self.auth_password_input,
                move |view,
                      _input,
                      event: &gpui_kit::component::input::InputEvent,
                      cx| {
                    if view.rest.is_hydrating_editor {
                        return;
                    }
                    if !matches!(event, gpui_kit::component::input::InputEvent::Change) {
                        return;
                    }
                    let Some(value) = view.rest.auth_type_select.read(cx).selected_value() else {
                        return;
                    };
                    if *value != "Basic" {
                        return;
                    }
                    let auth = request::rest_auth_from_editor(
                        Some("Basic"),
                        view.rest.auth_username_input.read(cx).value().as_ref(),
                        view.rest.auth_password_input.read(cx).value().as_ref(),
                        view.rest.auth_bearer_token_input.read(cx).value().as_ref(),
                    );
                    view.queue_gui_intent(
                        GuiIntent::SetRequestAuth {
                            request_id: view.rest.active_request_id.clone(),
                            auth,
                        },
                        cx,
                    );
                },
            ),
            cx.subscribe(
                &self.auth_bearer_token_input,
                move |view,
                      _input,
                      event: &gpui_kit::component::input::InputEvent,
                      cx| {
                    if view.rest.is_hydrating_editor {
                        return;
                    }
                    if !matches!(event, gpui_kit::component::input::InputEvent::Change) {
                        return;
                    }
                    let Some(value) = view.rest.auth_type_select.read(cx).selected_value() else {
                        return;
                    };
                    if *value != "Bearer" {
                        return;
                    }
                    let auth = request::rest_auth_from_editor(
                        Some("Bearer"),
                        view.rest.auth_username_input.read(cx).value().as_ref(),
                        view.rest.auth_password_input.read(cx).value().as_ref(),
                        view.rest.auth_bearer_token_input.read(cx).value().as_ref(),
                    );
                    view.queue_gui_intent(
                        GuiIntent::SetRequestAuth {
                            request_id: view.rest.active_request_id.clone(),
                            auth,
                        },
                        cx,
                    );
                },
            ),
            cx.subscribe(
                &self.pre_request_script_input,
                move |view,
                      input,
                      event: &gpui_kit::component::input::InputEvent,
                      cx| {
                    if view.rest.is_hydrating_editor {
                        return;
                    }
                    if matches!(event, gpui_kit::component::input::InputEvent::Change) {
                        let script = input.read(cx).value().to_string();
                        view.queue_gui_intent(
                            GuiIntent::SetRequestPreRequestScript {
                                request_id: view.rest.active_request_id.clone(),
                                script,
                            },
                            cx,
                        );
                    }
                    if input_event_uses_send_shortcut(event) {
                        view.execute_send_shortcut(cx);
                    }
                },
            ),
            cx.subscribe(
                &self.post_request_script_input,
                move |view,
                      input,
                      event: &gpui_kit::component::input::InputEvent,
                      cx| {
                    if view.rest.is_hydrating_editor {
                        return;
                    }
                    if matches!(event, gpui_kit::component::input::InputEvent::Change) {
                        let script = input.read(cx).value().to_string();
                        view.queue_gui_intent(
                            GuiIntent::SetRequestPostRequestScript {
                                request_id: view.rest.active_request_id.clone(),
                                script,
                            },
                            cx,
                        );
                    }
                    if input_event_uses_send_shortcut(event) {
                        view.execute_send_shortcut(cx);
                    }
                },
            ),
        ]
    }
}
