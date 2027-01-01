mod oauth;
use super::*;
use gpui_kit::component::{dialog::DialogButtonProps, input::Input, label::Label, select::Select};
use rustman_application::domain::{
    authentication::{ApiKeyAuth, ApiKeyPlacement},
    request::SecretInput,
    CredentialId,
};

impl RustmanAppView {
    pub(super) fn render_api_key_auth(&self, cx: &Context<Self>) -> impl IntoElement {
        let crate::gui::snapshot::AuthorizationItem::ApiKey(config) = &self.active_request().auth
        else {
            return div().into_any_element();
        };
        let config = config.clone();
        let id = config.credential;
        let available = self.snapshot.available_credentials.contains(&id);
        v_flex().flex_1().min_h_0().w_full().overflow_y_scrollbar().p(PANEL_PADDING).gap(WORKSPACE_GAP)
            .child(Label::new(format!("{} - {}", config.key, match config.placement { ApiKeyPlacement::Header => "Header", ApiKeyPlacement::Query => "Query parameter" })))
            .child(Label::new(if available { "Ready for this session" } else { "Value unavailable - configure the API key" }).text_sm())
            .child(Label::new(tr("Configuration is saved; the value is session-only. Templates resolve on Send. Matching manual fields are replaced. Redirects are disabled to avoid forwarding the key.")).whitespace_normal().text_sm())
            .child(h_flex().gap_2()
                .child(Button::new("configure-api-key").label(tr("Configure API key")).on_click(cx.listener(move |this,_,window,cx|this.edit_api_key(this.rest.active_request_id.clone(),config.clone(),window,cx))))
                .child(Button::new("clear-api-key-session").label(tr("Clear value")).on_click(cx.listener(move |this,_,_,cx|{this.queue_gui_intent(GuiIntent::ClearSessionCredential{id},cx);}))))
            .child(Button::new("clear-all-authentication").label(tr("Clear all session credentials")).on_click(cx.listener(|this,_,_,cx|this.confirm_clear_authentication(cx))))
            .into_any_element()
    }

    pub(super) fn confirm_clear_authentication(&self, cx: &mut Context<Self>) {
        let view = cx.entity();
        self.open_deferred_confirmation(cx,move |dialog,_,_| {
            let view=view.clone();
            dialog.title(tr("Clear all session credentials?"))
                .child(Label::new(tr(credential_policy::CLEAR_SESSION_HINT)).whitespace_normal())
                .confirm().button_props(DialogButtonProps::default().show_cancel(true).ok_text(tr("Clear all")).cancel_text(tr("Cancel")))
                .on_ok(move |_,_,cx|view.update(cx,|this,cx|this.queue_gui_intent(GuiIntent::ClearAuthenticationSession,cx)))
        });
    }

    pub(in crate::gui::views::app_view) fn edit_api_key(&mut self, request_id: String, config: ApiKeyAuth, window: &mut Window, cx: &mut Context<Self>) {
        let name = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(config.key)
                .placeholder("X-API-Key")
        });
        let secret = cx.new(|cx| {
            InputState::new(window, cx)
                .localized_placeholder("Session-only value or {{variable}}", window, cx)
                .masked(true)
        });
        let selected = if config.placement == ApiKeyPlacement::Header {
            0
        } else {
            1
        };
        let placement = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(vec!["Header", "Query parameter"]),
                Some(IndexPath::new(selected)),
                window,
                cx,
            )
        });
        let view = cx.entity();
        self.open_deferred_confirmation(cx, move |dialog,window,_| {
            let layout=ui_layout::DialogLayout::new(window.viewport_size(),px(600.));
            let name=name.clone();let secret=secret.clone();let placement=placement.clone();let view=view.clone();let request_id=request_id.clone();
            layout.frame(dialog).title(tr("API key authentication"))
                .child(layout.scrolling_form(px(360.)).gap(WORKSPACE_GAP)
                    .child(Label::new(tr("Name"))).child(Input::new(&name).w_full())
                    .child(Label::new(tr("Value (session only)"))).child(Input::new(&secret).mask_toggle().w_full())
                    .child(Label::new(credential_policy::SESSION_HINT).text_sm().whitespace_normal())
                    .child(Label::new(tr("Add to"))).child(Select::new(&placement).w_full())
                    .child(Label::new(tr("Re-enter the value when changing configuration. Query keys may appear in server logs and responses.")).text_sm().whitespace_normal()))
                .confirm().button_props(DialogButtonProps::default().show_cancel(true).ok_text(tr("Apply")).cancel_text(tr("Cancel")))
                .on_ok(move |_,_,cx| {
                    let key=name.read(cx).value().to_string();let value=secret.read(cx).value().to_string();
                    if key.trim().is_empty() || value.is_empty() {
                        view.update(cx,|this,cx|this.set_local_error_message("Enter an API key name and value",cx));
                        return false;
                    }
                    let placement=if placement.read(cx).selected_value().copied()==Some("Query parameter") {ApiKeyPlacement::Query} else {ApiKeyPlacement::Header};
                    view.update(cx,|this,cx|this.queue_gui_intent(GuiIntent::ConfigureApiKey{
                        request_id:request_id.clone(),config:ApiKeyAuth{credential:CredentialId::new(),key,placement},value:SecretInput::Known(value),
                    },cx))
                })
        });
    }
}
