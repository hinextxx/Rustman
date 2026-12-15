use super::*;
use gpui_kit::component::{Disableable, switch::Switch};
use rustman_application::{
    authentication::OAuthStatus,
    domain::authentication::{OAuthClientAuthentication, OAuthConfig, OAuthGrant},
};

impl RustmanAppView {
    pub(in crate::gui::views::app_view) fn render_oauth_auth(
        &self,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let crate::gui::snapshot::AuthorizationItem::OAuth(config) = &self.active_request().auth
        else {
            return div().into_any_element();
        };
        let config = config.clone();
        let credential = config.credential;
        let state = self.snapshot.oauth_statuses.get(&credential);
        let pending = self.snapshot.pending_oauth;
        let status = match state {
            None => "Credentials unavailable - configure this session",
            Some(OAuthStatus::Configured) => "Configured - get a token before Send",
            Some(OAuthStatus::Pending) => "Acquiring token...",
            Some(OAuthStatus::Ready) => "Token available for this session",
            Some(OAuthStatus::Expired) => "Token expired - acquire a new token",
            Some(OAuthStatus::Failed) => "Authorization failed or canceled - retry explicitly",
        };
        v_flex().w_full().flex_1().min_h_0().overflow_y_scrollbar().p(PANEL_PADDING).gap(WORKSPACE_GAP)
            .child(Label::new(if config.grant==OAuthGrant::ClientCredentials{"OAuth 2.0 - Client Credentials"}else{"OAuth 2.0 - Authorization Code + PKCE"}))
            .child(Label::new(status).text_sm())
            .child(Label::new(format!("Resource scope: {}",if config.resource_origin.is_empty(){"Not configured"}else{&config.resource_origin})).text_sm())
            .child(Label::new(tr("Client Secret and tokens are session-only. Send and Runner use the same token. Redirects are disabled; no automatic retry or authorization occurs on Send.")).text_sm().whitespace_normal())
            .child(h_flex().gap_2().flex_wrap()
                .child(Button::new("configure-oauth").label(tr("Configure")).disabled(pending.is_some()).on_click(cx.listener(move |this,_,window,cx|this.edit_oauth(this.rest.active_request_id.clone(),config.clone(),window,cx))))
                .child(Button::new("acquire-oauth").label(tr("Get Token")).disabled(pending.is_some()).on_click(cx.listener(|this,_,_,cx|{if this.flush_active_rest_request(cx){this.queue_gui_intent(GuiIntent::AcquireOAuth{request_id:this.rest.active_request_id.clone()},cx);}})))
                .child(Button::new("refresh-oauth").label(tr("Refresh Token")).disabled(pending.is_some() || !self.snapshot.refreshable_oauth.contains(&credential)).on_click(cx.listener(|this,_,_,cx|{if this.flush_active_rest_request(cx){this.queue_gui_intent(GuiIntent::RefreshOAuth{request_id:this.rest.active_request_id.clone()},cx);}})))
                .child(Button::new("cancel-oauth").label(tr("Cancel")).disabled(pending.is_none()).on_click(cx.listener(move |this,_,_,cx|{if let Some(id)=pending {this.tx.cancel_oauth(id);this.set_local_toast_message("Canceling authorization...",cx);}})))
                .child(Button::new("clear-oauth").label(tr("Clear credentials")).on_click(cx.listener(move |this,_,_,cx|{this.queue_gui_intent(GuiIntent::ClearSessionCredential{id:credential},cx);}))))
            .child(Button::new("clear-all-oauth").label(tr("Clear all session credentials")).on_click(cx.listener(|this,_,_,cx|this.confirm_clear_authentication(cx))))
            .into_any_element()
    }

    pub(in crate::gui::views::app_view) fn edit_oauth(&mut self, request_id: String, config: OAuthConfig, window: &mut Window, cx: &mut Context<Self>) {
        let mut input = |value: String, placeholder: &str, cx: &mut Context<Self>| {
            cx.new(|cx| {
                InputState::new(window, cx)
                    .default_value(value)
                    .placeholder(placeholder.to_string())
            })
        };
        let token = input(config.token_url.clone(), "https://issuer.example/token", cx);
        let authorization = input(
            config.authorization_url.clone(),
            "https://issuer.example/authorize (PKCE only)",
            cx,
        );
        let client = input(config.client_id.clone(), "Client ID", cx);
        let scopes = input(config.scopes.clone(), "Space-separated scopes", cx);
        let origin = input(
            config.resource_origin.clone(),
            "https://api.example.com",
            cx,
        );
        let secret = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .localized_placeholder("Re-enter Client Secret for this session", window, cx)
        });
        let grant = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(vec!["Client Credentials", "Authorization Code + PKCE"]),
                Some(IndexPath::new(
                    if config.grant == OAuthGrant::ClientCredentials {
                        0
                    } else {
                        1
                    },
                )),
                window,
                cx,
            )
        });
        let client_auth = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(vec!["Basic header", "Request body"]),
                Some(IndexPath::new(
                    if config.client_authentication == OAuthClientAuthentication::Basic {
                        0
                    } else {
                        1
                    },
                )),
                window,
                cx,
            )
        });
        let proxy = cx.new(|_| config.use_workspace_proxy);
        let mut choices = vec![("System trust / no client certificate".to_string(), None)];
        choices.extend(
            self.snapshot
                .tls_profiles
                .iter()
                .filter(|p| p.enabled)
                .map(|p| {
                    (
                        format!("{} - {} ({})", p.name, p.origin, p.id),
                        Some(rustman_application::domain::tls::TlsProfileRef::Profile { id: p.id }),
                    )
                }),
        );
        let selected = choices
            .iter()
            .position(|(_, id)| *id == config.token_tls_profile);
        if selected.is_none() {
            choices.push((
                "Unavailable profile - choose a replacement".into(),
                config.token_tls_profile.clone(),
            ));
        }
        let tls = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(
                    choices
                        .iter()
                        .map(|(label, _)| label.clone())
                        .collect::<Vec<_>>(),
                ),
                Some(IndexPath::new(selected.unwrap_or(choices.len() - 1))),
                window,
                cx,
            )
        });
        let view = cx.entity();
        self.open_deferred_confirmation(cx,move |dialog,window,cx|{
            let layout=ui_layout::DialogLayout::new(window.viewport_size(),px(680.));
            let mut fields=layout.content().gap(WORKSPACE_GAP).child(Label::new(tr("Grant type"))).child(Select::new(&grant).w_full());
            for (label,input) in [("Authorization endpoint (PKCE only)",&authorization),("Token endpoint",&token),("Client ID",&client),("Client Secret (optional for public PKCE clients)",&secret),("Scopes",&scopes),("Allowed resource origin",&origin)] {
                fields=fields.child(Label::new(label)).child(Input::new(input).w_full());
            }
            let toggle=proxy.clone();
            fields=fields.child(Label::new(tr("Client authentication"))).child(Select::new(&client_auth).w_full())
                .child(Label::new(tr("Token endpoint TLS profile (independent of resource)"))).child(Select::new(&tls).w_full())
                .child(h_flex().gap_2().items_center().child(Switch::new("oauth-use-proxy").checked(*proxy.read(cx)).on_click(move |checked,window,cx|{toggle.update(cx,|state,cx|{*state = *checked;cx.notify();});window.refresh();})).child(Label::new(tr("Use workspace proxy for token endpoint"))))
                .child(Label::new(tr("PKCE opens your system browser and uses http://127.0.0.1:<ephemeral-port>/oauth/callback. The provider must allow native loopback redirects. Browser authorization expires after two minutes. Token TLS/proxy settings do not configure the browser.")).whitespace_normal().text_sm());
            let grant=grant.clone();let authorization=authorization.clone();let token=token.clone();let client=client.clone();let secret=secret.clone();let scopes=scopes.clone();let origin=origin.clone();let client_auth=client_auth.clone();let tls=tls.clone();let choices=choices.clone();let proxy=proxy.clone();let view=view.clone();let request_id=request_id.clone();
            layout.frame(dialog).title(tr("OAuth 2.0 configuration"))
                .child(layout.scrolling_form(px(520.)).child(fields))
                .confirm().button_props(DialogButtonProps::default().show_cancel(true).ok_text(tr("Apply")).cancel_text(tr("Cancel")))
                .on_ok(move |_,_,cx|{
                    let config=OAuthConfig{grant:if grant.read(cx).selected_value().copied()==Some("Authorization Code + PKCE"){OAuthGrant::AuthorizationCodePkce}else{OAuthGrant::ClientCredentials},authorization_url:authorization.read(cx).value().to_string(),credential:CredentialId::new(),token_url:token.read(cx).value().to_string(),client_id:client.read(cx).value().to_string(),scopes:scopes.read(cx).value().to_string(),resource_origin:origin.read(cx).value().to_string(),client_authentication:if client_auth.read(cx).selected_value().copied()==Some("Request body"){OAuthClientAuthentication::Body}else{OAuthClientAuthentication::Basic},use_workspace_proxy:*proxy.read(cx),token_tls_profile:tls.read(cx).selected_value().and_then(|label|choices.iter().find(|(name,_)|name==label)).and_then(|(_,value)|value.clone())};
                    let value=secret.read(cx).value().to_string();
                    view.update(cx,|this,cx|this.queue_gui_intent(GuiIntent::ConfigureOAuth{request_id:request_id.clone(),config,secret:SecretInput::Known(value)},cx))
                })
        });
    }
}
