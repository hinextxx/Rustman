use gpui_kit::component::input::EditorState;
use super::*;
use gpui_kit::component::{
    Disableable, WindowExt, dialog::DialogButtonProps, label::Label, select::Select, switch::Switch,
};
use rustman_application::{
    authentication::OAuthStatus,
    domain::{
        ExecutionId,
        authentication::{ApiKeyAuth, OAuthConfig, SessionAuthorization},
        tls::TlsProfileRef,
    },
};

// Dialogs render inside the host view. Capture display data before opening;
// never borrow/update the host while its dialog layer is being rendered.
#[derive(Clone)]
struct SecurityActions {
    request_id: String,
    settings: HttpSecurity,
    api_ready: bool,
    oauth_status: Option<OAuthStatus>,
    refreshable: bool,
    pending: Option<ExecutionId>,
    graphql: bool,
    socketio: bool,
}

const SESSION_LIFETIME_HINT: &str = credential_policy::SESSION_HINT;
const SAVED_POLICY_HINT: &str = "Saved with the request: authentication configuration, TLS selection and explicit connection JSON. Resource TLS and OAuth token-endpoint TLS are independent.";

fn security_status(state: &SecurityActions) -> &'static str {
    match &state.settings.authentication {
        None => "Manual headers / legacy authorization",
        Some(SessionAuthorization::ApiKey(_)) if state.api_ready => {
            "API key ready for this session"
        }
        Some(SessionAuthorization::ApiKey(_)) => "API key unavailable - configure its value",
        Some(SessionAuthorization::OAuth(_)) => match state.oauth_status {
            Some(OAuthStatus::Configured) => "OAuth credentials configured - get a token",
            Some(OAuthStatus::Ready) => "OAuth token ready for this session",
            Some(OAuthStatus::Pending) => "Acquiring OAuth token...",
            Some(OAuthStatus::Expired) => "OAuth token expired - acquire or refresh explicitly",
            Some(OAuthStatus::Failed) => "OAuth failed or canceled - retry explicitly",
            _ => "OAuth configured - configure session credentials and get a token",
        },
    }
}

fn security_action(
    view: &Entity<RustmanAppView>,
    id: &'static str,
    label: &'static str,
    disabled: bool,
    action: impl Fn(&mut RustmanAppView, &mut Window, &mut Context<RustmanAppView>) + 'static,
) -> Button {
    let view = view.clone();
    Button::new(id)
        .label(label)
        .disabled(disabled)
        .on_click(move |_, window, cx| {
            window.close_dialog(cx);
            view.update(cx, |this, cx| action(this, window, cx));
        })
}

fn security_actions(state: &SecurityActions, view: &Entity<RustmanAppView>) -> impl IntoElement {
    let api = match &state.settings.authentication {
        Some(SessionAuthorization::ApiKey(value)) => value.clone(),
        _ => ApiKeyAuth::default(),
    };
    let oauth = match &state.settings.authentication {
        Some(SessionAuthorization::OAuth(value)) => value.clone(),
        _ => OAuthConfig::default(),
    };
    let credential = state
        .settings
        .authentication
        .as_ref()
        .map(SessionAuthorization::credential);
    let is_oauth = matches!(
        state.settings.authentication,
        Some(SessionAuthorization::OAuth(_))
    );
    let pending = state.pending;
    let api_id = state.request_id.clone();
    let oauth_id = state.request_id.clone();
    let acquire_id = state.request_id.clone();
    let refresh_id = state.request_id.clone();
    let reset_id = state.request_id.clone();
    let transport_id = state.request_id.clone();
    let init_id = state.request_id.clone();
    let namespace_id = state.request_id.clone();
    v_flex().w_full().gap(WORKSPACE_GAP)
        .child(Label::new(security_status(state)))
        .child(Label::new(SESSION_LIFETIME_HINT).whitespace_normal().text_sm())
        .child(Label::new(if state.socketio { "Session authentication applies only to the HTTP handshake. The Authorization tab or explicit namespace JSON supplies namespace credentials separately. Clearing or expiring session credentials stops the connection." } else { "Session authentication overrides legacy authorization. Values and tokens are never saved. Redirects are disabled. Clearing, replacing or expiring credentials stops active streams; reconnect explicitly." }).whitespace_normal().text_sm())
        .child(h_flex().gap_2().flex_wrap()
            .child(security_action(view, "network-api-key", "API Key...", pending.is_some(), move |this, window, cx| this.edit_api_key(api_id.clone(), api.clone(), window, cx)))
            .child(security_action(view, "network-oauth", "OAuth 2.0...", pending.is_some(), move |this, window, cx| this.edit_oauth(oauth_id.clone(), oauth.clone(), window, cx)))
            .child(security_action(view, "network-manual-auth", "Use manual auth", credential.is_none() || pending.is_some(), move |this, _, cx| {
                let mut settings = this.network_security_settings(&reset_id); settings.authentication = None;
                this.queue_gui_intent(GuiIntent::SetNetworkSecurity { request_id: reset_id.clone(), settings }, cx);
            })))
        .child(h_flex().gap_2().flex_wrap()
            .child(security_action(view, "network-get-token", "Get Token", !is_oauth || pending.is_some(), move |this, _, cx| { this.queue_gui_intent(GuiIntent::AcquireOAuth { request_id: acquire_id.clone() }, cx); }))
            .child(security_action(view, "network-refresh-token", "Refresh", !state.refreshable || pending.is_some(), move |this, _, cx| { this.queue_gui_intent(GuiIntent::RefreshOAuth { request_id: refresh_id.clone() }, cx); }))
            .child(security_action(view, "network-cancel-token", "Cancel", pending.is_none(), move |this, _, cx| { if let Some(id) = pending { this.tx.cancel_oauth(id); this.set_local_toast_message("Canceling authorization...", cx); } }))
            .child(security_action(view, "network-clear-token", "Clear credentials", credential.is_none(), move |this, _, cx| { if let Some(id) = credential { this.queue_gui_intent(GuiIntent::ClearSessionCredential { id }, cx); } })))
        .child(security_action(view, "network-transport", "Resource TLS / proxy...", false, move |this, window, cx| this.edit_network_transport(transport_id.clone(), window, cx)))
        .when(state.socketio, |content| content.child(security_action(view, "network-namespace-auth", "Namespace authentication...", false, move |this, window, cx| this.edit_namespace_auth(namespace_id.clone(), window, cx))))
        .when(state.graphql, |content| content.child(security_action(view, "network-subscription-init", "Subscription initialization...", false, move |this, window, cx| this.edit_subscription_init(init_id.clone(), window, cx))))
        .child(Label::new(SAVED_POLICY_HINT).text_sm().whitespace_normal())
        .child(Label::new("Save the request to persist changes. Actions close this panel; reopen it for the latest session status.").text_sm().whitespace_normal())
}

impl RustmanAppView {
    pub(in crate::gui::views::app_view) fn open_network_security(
        &mut self,
        request_id: Option<String>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(request_id) = request_id else {
            self.set_local_toast_message(
                "Save or create the request before configuring security",
                cx,
            );
            return;
        };
        let settings = self.network_security_settings(&request_id);
        let credential = settings
            .authentication
            .as_ref()
            .map(SessionAuthorization::credential);
        let actions = SecurityActions {
            socketio: self.snapshot.sidebar.requests.iter().any(|r| r.id == request_id && matches!(r.definition.protocol, rustman_application::domain::request::ProtocolDefinition::SocketIo(_))),
            graphql: self.snapshot.sidebar.requests.iter().any(|r| r.id == request_id && matches!(r.definition.protocol, rustman_application::domain::request::ProtocolDefinition::Graphql(_))),
            request_id,
            settings,
            api_ready: credential
                .is_some_and(|id| self.snapshot.available_credentials.contains(&id)),
            oauth_status: credential
                .and_then(|id| self.snapshot.oauth_statuses.get(&id))
                .cloned(),
            refreshable: credential.is_some_and(|id| self.snapshot.refreshable_oauth.contains(&id)),
            pending: self.snapshot.pending_oauth,
        };
        let view = cx.entity();
        self.open_deferred_confirmation(cx, move |dialog, window, _| {
            let layout = ui_layout::DialogLayout::new(window.viewport_size(), px(620.));
            layout.frame(dialog)
                .title(tr("Connection security"))
                .child(
                    layout.scrolling_form(px(420.))
                        .child(security_actions(&actions, &view)),
                )
                .confirm()
                .button_props(
                    DialogButtonProps::default().show_cancel(true)
                        .ok_text(tr("Done"))
                        .cancel_text(tr("Close")),
                )
        });
    }

    fn edit_network_transport(
        &mut self,
        request_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let settings = self.network_security_settings(&request_id);
        let proxy_supported = self.snapshot.sidebar.requests.iter().any(|request| request.id == request_id
            && matches!(request.definition.protocol, rustman_application::domain::request::ProtocolDefinition::Http(_)
                | rustman_application::domain::request::ProtocolDefinition::Graphql(_)
                | rustman_application::domain::request::ProtocolDefinition::Sse(_)));
        // Preserve invalid saved state until the user explicitly clears it.
        let proxy = cx.new(|_| settings.use_workspace_proxy);
        let mut choices = vec![("System trust / no client certificate".to_string(), None)];
        choices.extend(
            self.snapshot
                .tls_profiles
                .iter()
                .filter(|p| p.enabled)
                .map(|p| {
                    (
                        format!("{} - {} ({})", p.name, p.origin, p.id),
                        Some(TlsProfileRef::Profile { id: p.id }),
                    )
                }),
        );
        let selected = choices
            .iter()
            .position(|(_, id)| *id == settings.tls_profile);
        if selected.is_none() {
            choices.push((
                "Unavailable profile - choose a replacement".into(),
                settings.tls_profile.clone(),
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
        self.open_deferred_confirmation(cx, move |dialog, window, cx| {
            let layout = ui_layout::DialogLayout::new(window.viewport_size(), px(620.));
            let toggle = proxy.clone(); let proxy_save = proxy.clone(); let tls_save = tls.clone(); let choices = choices.clone(); let view = view.clone(); let request_id = request_id.clone();
            layout.frame(dialog).title(tr("Resource transport"))
                .child(layout.scrolling_form(px(240.)).gap(WORKSPACE_GAP)
                    .child(Label::new(tr("TLS profile (exact resource origin)")))
                    .child(Select::new(&tls).w_full())
                    .child(h_flex().items_center().gap_2().child(Switch::new("network-resource-proxy")
                        .disabled(!proxy_supported && !*proxy.read(cx)).checked(*proxy.read(cx))
                        .tooltip(if proxy_supported { "Use explicitly configured workspace proxy routing" } else { "Proxy routing is unsupported here; an existing selection may only be cleared" })
                        .on_click(move |checked, window, cx| { toggle.update(cx, |value, cx| { *value = *checked; cx.notify(); }); window.refresh(); })).child(Label::new(tr("Use workspace proxy"))))
                    .child(Label::new("Configure profiles in Settings. WSS uses the equivalent HTTPS origin (same host and port). gRPC, WebSocket, Socket.IO and GraphQL subscriptions reject proxies; HTTP mTLS with a proxy is also unsupported. Missing configuration fails closed.").text_sm().whitespace_normal()))
                .confirm().button_props(DialogButtonProps::default().show_cancel(true).ok_text(tr("Apply")).cancel_text(tr("Cancel")))
                .on_ok(move |_, _, cx| view.update(cx, |this, cx| {
                    if !proxy_supported && *proxy_save.read(cx) {
                        this.set_local_error_message("This protocol does not support a proxy. Explicitly clear Use workspace proxy, or cancel to keep the current configuration.", cx);
                        return false;
                    }
                    let mut settings = this.network_security_settings(&request_id);
                    settings.tls_profile = tls_save.read(cx).selected_value().and_then(|label| choices.iter().find(|(name, _)| name == label)).and_then(|(_, value)| value.clone());
                    settings.use_workspace_proxy = *proxy_save.read(cx);
                    this.queue_gui_intent(GuiIntent::SetNetworkSecurity { request_id: request_id.clone(), settings }, cx)
                }))
        });
    }
}

impl RustmanAppView {
    fn edit_subscription_init(&mut self, request_id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.edit_connection_payload(request_id, false, window, cx);
    }
    fn edit_namespace_auth(&mut self, request_id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.edit_connection_payload(request_id, true, window, cx);
    }
    fn edit_connection_payload(&mut self, request_id: String, socketio: bool, window: &mut Window, cx: &mut Context<Self>) {
                let value = self.snapshot.sidebar.requests.iter().find(|r| r.id == request_id)
            .and_then(|r| match &r.definition.protocol {
                rustman_application::domain::request::ProtocolDefinition::Graphql(g) => Some(g.connection_init.clone()),
                rustman_application::domain::request::ProtocolDefinition::SocketIo(s) => Some(s.namespace_auth.clone()),
                _ => None,
            }).unwrap_or_default();
        let input = cx.new(|cx| EditorState::new(window, cx).language("json").default_value(value).placeholder("{}"));
        let view = cx.entity();
        self.open_deferred_confirmation(cx, move |dialog, window, _| {
            let layout = ui_layout::DialogLayout::new(window.viewport_size(), px(660.));
            let height = px(260.).min(window.viewport_size().height * 0.35);
            let input = input.clone(); let save = input.clone(); let view = view.clone(); let request_id = request_id.clone();
            layout.frame(dialog).title(if socketio { "Socket.IO namespace authentication" } else { "GraphQL subscription initialization" })
                .child(layout.scrolling_form(px(360.)).gap(WORKSPACE_GAP)
                    .child(Label::new(if socketio { "Namespace CONNECT payload (JSON object; blank uses the Authorization tab)" } else { "connection_init payload (JSON object)" }).text_sm())
                    .child(div().h(height).min_h_0().overflow_hidden().child(gpui_kit::component::input::Editor::new(&input).h_full().w_full()))
                    .child(Label::new("Separate from handshake headers; headers and session tokens are not copied here. JSON supports {{variables}}. This input is saved locally and excluded from credential-free exports. Do not paste production tokens.").text_sm().whitespace_normal()))
                .confirm().button_props(DialogButtonProps::default().show_cancel(true).ok_text(tr("Apply")).cancel_text(tr("Cancel")))
                .on_ok(move |_, _, cx| view.update(cx, |this, cx| {
                    let input = save.read(cx).value().to_string();
                    if input.len() > 16384 { this.set_local_error_message("Connection init exceeds 16384 bytes", cx); return false; }
                    let intent = if socketio { GuiIntent::SetSocketIoNamespaceAuth { request_id: request_id.clone(), input } }
                        else { GuiIntent::SetGraphqlConnectionInit { request_id: request_id.clone(), input } };
                    this.queue_gui_intent(intent, cx)
                }))
        });
    }
}
