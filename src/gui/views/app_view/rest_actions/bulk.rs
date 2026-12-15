use super::*;

impl RustmanAppView {
    pub(in crate::gui::views::app_view) fn rest_bulk_rows(
        &self,
        kind: KeyValueKind,
        cx: &Context<Self>,
    ) -> Vec<KeyValueItem> {
        match kind {
            KeyValueKind::Params => self.collect_key_value_items(KeyValueKind::Params, cx),
            KeyValueKind::Headers => self.collect_key_value_items(KeyValueKind::Headers, cx),
            KeyValueKind::BodyForm => self.collect_key_value_items(KeyValueKind::BodyForm, cx),
            KeyValueKind::Variables => self.collect_key_value_items(KeyValueKind::Variables, cx),
            KeyValueKind::GraphqlHeaders => Vec::new(),
        }
    }

    pub(in crate::gui::views::app_view) fn apply_rest_bulk_value(
        &mut self,
        kind: KeyValueKind,
        value: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let rows = rest_rows_from_bulk_text(&value);
        let editor_rows = {
            let app = cx.borrow_mut();
            build_key_value_item_editor_rows(&rows, window, app)
        };

        match kind {
            KeyValueKind::Params => {
                self.rest.params_editor = KeyValueEditorState { rows: editor_rows }
            }
            KeyValueKind::Headers => {
                self.rest.headers_editor = KeyValueEditorState { rows: editor_rows }
            }
            KeyValueKind::BodyForm => {
                self.rest.body_form_editor = KeyValueEditorState { rows: editor_rows }
            }
            KeyValueKind::Variables => {
                self.rest.variables_editor = KeyValueEditorState { rows: editor_rows }
            }
            KeyValueKind::GraphqlHeaders => return,
        }

        self.wire_key_value_editor_inputs(kind, self.key_value_request_context_id(kind), cx);
        self.send_key_value_update(kind, self.key_value_request_context_id(kind), cx);
    }

    pub(in crate::gui::views::app_view) fn toggle_rest_bulk_mode(
        &mut self,
        kind: KeyValueKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let currently_bulk = match kind {
            KeyValueKind::Params => self.rest.params_bulk_mode,
            KeyValueKind::Headers => self.rest.headers_bulk_mode,
            KeyValueKind::BodyForm => self.rest.body_form_bulk_mode,
            KeyValueKind::Variables => self.rest.variables_bulk_mode,
            KeyValueKind::GraphqlHeaders => return,
        };
        if !currently_bulk {
            let rows = self.rest_bulk_rows(kind, cx);
            let restored = rest_rows_from_bulk_text(&rest_bulk_text(&rows));
            let editors = match kind {
                KeyValueKind::Params => &self.rest.params_editor,
                KeyValueKind::Headers => &self.rest.headers_editor,
                KeyValueKind::BodyForm => &self.rest.body_form_editor,
                KeyValueKind::Variables => &self.rest.variables_editor,
                KeyValueKind::GraphqlHeaders => return,
            };
            // The simple bulk format cannot represent every table draft safely.
            if !common::bulk_roundtrip_preserves_rows(&rows, &restored, editors, cx) {
                self.set_local_error_message(common::LOSSY_BULK_MESSAGE, cx);
                return;
            }
        }
        let next = match kind {
            KeyValueKind::Params => {
                self.rest.params_bulk_mode = !self.rest.params_bulk_mode;
                self.rest.params_bulk_mode
            }
            KeyValueKind::Headers => {
                self.rest.headers_bulk_mode = !self.rest.headers_bulk_mode;
                self.rest.headers_bulk_mode
            }
            KeyValueKind::BodyForm => {
                self.rest.body_form_bulk_mode = !self.rest.body_form_bulk_mode;
                self.rest.body_form_bulk_mode
            }
            KeyValueKind::Variables => {
                self.rest.variables_bulk_mode = !self.rest.variables_bulk_mode;
                self.rest.variables_bulk_mode
            }
            KeyValueKind::GraphqlHeaders => return,
        };

        if next {
            let value = rest_bulk_text(&self.rest_bulk_rows(kind, cx));
            match kind {
                KeyValueKind::Params => self.rest.params_bulk_input.update(cx, |state, cx| {
                    state.set_value(value.clone(), window, cx);
                }),
                KeyValueKind::Headers => self.rest.headers_bulk_input.update(cx, |state, cx| {
                    state.set_value(value.clone(), window, cx);
                }),
                KeyValueKind::BodyForm => self.rest.body_form_bulk_input.update(cx, |state, cx| {
                    state.set_value(value.clone(), window, cx);
                }),
                KeyValueKind::Variables => {
                    self.rest.variables_bulk_input.update(cx, |state, cx| {
                        state.set_value(value.clone(), window, cx);
                    })
                }
                KeyValueKind::GraphqlHeaders => {}
            }
        }

        self.set_local_toast_message(
            match (kind, next) {
                (KeyValueKind::Params, true) => "Enabled REST params bulk edit",
                (KeyValueKind::Params, false) => "Disabled REST params bulk edit",
                (KeyValueKind::Headers, true) => "Enabled REST headers bulk edit",
                (KeyValueKind::Headers, false) => "Disabled REST headers bulk edit",
                (KeyValueKind::BodyForm, true) => "Enabled REST body form bulk edit",
                (KeyValueKind::BodyForm, false) => "Disabled REST body form bulk edit",
                (KeyValueKind::Variables, true) => "Enabled REST variables bulk edit",
                (KeyValueKind::Variables, false) => "Disabled REST variables bulk edit",
                (KeyValueKind::GraphqlHeaders, _) => "",
            },
            cx,
        );
    }

    pub(in crate::gui::views::app_view) fn toggle_rest_bulk_soft_wrap(
        &mut self,
        kind: KeyValueKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let next = match kind {
            KeyValueKind::Params => {
                self.rest.params_bulk_soft_wrap = !self.rest.params_bulk_soft_wrap;
                self.rest.params_bulk_soft_wrap
            }
            KeyValueKind::Headers => {
                self.rest.headers_bulk_soft_wrap = !self.rest.headers_bulk_soft_wrap;
                self.rest.headers_bulk_soft_wrap
            }
            KeyValueKind::BodyForm => {
                self.rest.body_form_bulk_soft_wrap = !self.rest.body_form_bulk_soft_wrap;
                self.rest.body_form_bulk_soft_wrap
            }
            KeyValueKind::Variables => {
                self.rest.variables_bulk_soft_wrap = !self.rest.variables_bulk_soft_wrap;
                self.rest.variables_bulk_soft_wrap
            }
            KeyValueKind::GraphqlHeaders => return,
        };

        match kind {
            KeyValueKind::Params => self.rest.params_bulk_input.update(cx, |state, cx| {
                state.set_soft_wrap(next, window, cx);
            }),
            KeyValueKind::Headers => self.rest.headers_bulk_input.update(cx, |state, cx| {
                state.set_soft_wrap(next, window, cx);
            }),
            KeyValueKind::BodyForm => self.rest.body_form_bulk_input.update(cx, |state, cx| {
                state.set_soft_wrap(next, window, cx);
            }),
            KeyValueKind::Variables => self.rest.variables_bulk_input.update(cx, |state, cx| {
                state.set_soft_wrap(next, window, cx);
            }),
            KeyValueKind::GraphqlHeaders => {}
        }

        self.set_local_toast_message(
            match (kind, next) {
                (KeyValueKind::Params, true) => "Enabled REST params line wrap",
                (KeyValueKind::Params, false) => "Disabled REST params line wrap",
                (KeyValueKind::Headers, true) => "Enabled REST headers line wrap",
                (KeyValueKind::Headers, false) => "Disabled REST headers line wrap",
                (KeyValueKind::BodyForm, true) => "Enabled REST body form line wrap",
                (KeyValueKind::BodyForm, false) => "Disabled REST body form line wrap",
                (KeyValueKind::Variables, true) => "Enabled REST variables line wrap",
                (KeyValueKind::Variables, false) => "Disabled REST variables line wrap",
                (KeyValueKind::GraphqlHeaders, _) => "",
            },
            cx,
        );
    }
}
