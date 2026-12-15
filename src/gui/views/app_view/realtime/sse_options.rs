use super::*;
use gpui_kit::component::{
    checkbox::Checkbox, dialog::DialogButtonProps, input::Input, label::Label, select::Select,
    WindowExt,
};
use rustman_application::domain::request::{
    HeaderAuthKind, HeaderAuthorization, ProtocolDefinition, SecretInput, SseOptions,
};

struct SseOptionsEditor {
    headers: Entity<input_rows::InputRowsEditor>,
    auth: Entity<SelectState<Vec<&'static str>>>,
    username: Entity<InputState>,
    password: Entity<InputState>,
    token: Entity<InputState>,
    enabled: bool,
    original_auth: HeaderAuthorization,
}

impl SseOptionsEditor {
    fn new(options: &SseOptions, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let selected = match options.auth.kind {
            HeaderAuthKind::Basic => 1,
            HeaderAuthKind::Bearer => 2,
            _ => 0,
        };
        let auth = cx.new(|cx| {
            SelectState::new(
                vec!["None", "Basic", "Bearer"],
                Some(IndexPath::default().row(selected)),
                window,
                cx,
            )
        });
        cx.subscribe(
            &auth,
            |_, _, _: &gpui_kit::component::select::SelectEvent<Vec<&'static str>>, cx| cx.notify(),
        )
        .detach();
        Self {
            original_auth: options.auth.clone(),
            headers: cx.new(|cx| input_rows::InputRowsEditor::new(&options.headers, window, cx)),
            auth,
            username: cx.new(|cx| {
                InputState::new(window, cx)
                    .localized_placeholder("Username", window, cx)
                    .default_value(options.auth.username.clone())
            }),
            password: cx.new(|cx| {
                InputState::new(window, cx)
                    .localized_placeholder("Password", window, cx)
                    .masked(true)
                    .default_value(
                        options
                            .auth
                            .password
                            .value()
                            .unwrap_or_default()
                            .to_string(),
                    )
            }),
            token: cx.new(|cx| {
                InputState::new(window, cx)
                    .localized_placeholder("Bearer token", window, cx)
                    .masked(true)
                    .default_value(options.auth.token.value().unwrap_or_default().to_string())
            }),
            enabled: options.auth.enabled,
        }
    }

    fn value(&self, cx: &App) -> Result<SseOptions, String> {
        let kind = match self.auth.read(cx).selected_value().copied() {
            Some("Basic") => HeaderAuthKind::Basic,
            Some("Bearer") => HeaderAuthKind::Bearer,
            _ => HeaderAuthKind::None,
        };
        Ok(SseOptions { security: Default::default(),
            headers: self.headers.read(cx).value(cx)?,
            auth: HeaderAuthorization {
                enabled: self.enabled,
                kind,
                username: self.username.read(cx).value().to_string(),
                password: retained_secret(
                    &self.original_auth.password,
                    self.password.read(cx).value().to_string(),
                ),
                token: retained_secret(
                    &self.original_auth.token,
                    self.token.read(cx).value().to_string(),
                ),
            },
        })
    }
}

impl Render for SseOptionsEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex().size_full().min_h_0().gap_3()
            .child(h_flex().gap_2().child(Label::new(tr("Authorization")))
                .child(Select::new(&self.auth).w(px(180.)))
                .child(Checkbox::new("sse-auth-enabled").label(tr("Enabled")).checked(self.enabled)
                    .on_click(cx.listener(|this, value, _, cx| { this.enabled = *value; cx.notify(); }))))
            .when(self.auth.read(cx).selected_value().copied() == Some("Basic"), |this| this.child(h_flex().gap_2()
                .child(Input::new(&self.username).flex_1())
                .child(Input::new(&self.password).flex_1().mask_toggle())))
            .when(self.auth.read(cx).selected_value().copied() == Some("Bearer"), |this| this.child(h_flex()
                .child(Input::new(&self.token).flex_1().mask_toggle())))
            .child(Label::new("Only the selected authorization type is sent. Generated Authorization overrides manual rows.").text_sm().whitespace_normal())
            .child(credential_policy::saved_literal_hint())
            .child(Label::new(tr("Headers")).text_sm())
            .child(v_flex().flex_1().min_h_0().child(self.headers.clone()))
    }
}

impl RustmanAppView {
    pub(super) fn edit_sse_options(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(request) = self.native_realtime_request(RealtimeMode::Sse) else {
            self.ensure_native_realtime_request(RealtimeMode::Sse, cx);
            self.set_local_toast_message("Creating an SSE request; open options when ready", cx);
            return;
        };
        let ProtocolDefinition::Sse(definition) = &request.definition.protocol else {
            return;
        };
        let id = request.id.clone();
        let editor = cx.new(|cx| SseOptionsEditor::new(&definition.options, window, cx));
        let view = cx.entity();
        window.open_alert_dialog(cx, move |dialog, window, _| {
            let layout = ui_layout::DialogLayout::new(window.viewport_size(), px(760.));
            let editor_for_save = editor.clone();
            let view = view.clone();
            let id = id.clone();
            layout.frame(dialog)
                .title(Label::new(tr("SSE request options")))
                .child(
                    layout.pane(px(380.))
                        .child(editor.clone()),
                )
                .confirm()
                .button_props(
                    DialogButtonProps::default().show_cancel(true)
                        .ok_text(tr("Apply"))
                        .cancel_text(tr("Cancel")),
                )
                .on_ok(move |_, _, cx| {
                    let options = editor_for_save.read(cx).value(cx);
                    view.update(cx, |this, cx| match options {
                        Ok(options) => this.queue_gui_intent(
                            GuiIntent::SetSseOptions {
                                request_id: id.clone(),
                                options,
                            },
                            cx,
                        ),
                        Err(error) => {
                            this.set_local_error_message(error, cx);
                            false
                        }
                    })
                })
        });
    }
}

fn retained_secret(original: &SecretInput, edited: String) -> SecretInput {
    if matches!(original, SecretInput::Unavailable) && edited.is_empty() {
        SecretInput::Unavailable
    } else {
        SecretInput::Known(edited)
    }
}
