use super::*;
use gpui_kit::component::{
    dialog::DialogButtonProps, input::Input, label::Label, list::ListItem, select::Select,
    switch::Switch,
};
use rustman_application::domain::{
    request::ProtocolDefinition,
    tls::{TlsClientFiles, TlsProfile, TlsProfileRef},
    TlsProfileId,
};

mod editor;

pub(super) const TLS_SETTINGS_DESCRIPTION: &str =
    "Private CA and client certificates for REST, Runner, GraphQL, SSE, WebSocket, Socket.IO, MQTT, NATS, Redis and raw TCP TLS. Profiles match one exact origin.";
pub(super) const TLS_SCOPE_HELP: &str =
    "Use https://host[:port] for HTTPS and WSS, including Socket.IO and MQTT over WSS. Use mqtts://host[:port] for MQTTS, tcps://host:port for TCP TLS, tls://IP:port for NATS and rediss://IP:port for Redis. NATS and Redis require an explicit CA. Match the exact origin without a path.";

impl RustmanAppView {
    pub(super) fn render_tls_profiles(&self, cx: &Context<Self>) -> impl IntoElement {
        v_flex().w_full().min_w_0().gap_3()
            .child(Label::new(tr(TLS_SCOPE_HELP)).text_sm().whitespace_normal())
            .child(Label::new(tr("PEM CA bundles and client chains with unencrypted PKCS#8 keys. Only local file references are saved. No system trust changes.")).text_sm().whitespace_normal())
            .child(Button::new("add-tls-profile").label(tr("Add TLS profile")).icon(IconName::Plus)
                .on_click(cx.listener(|this, _, window, cx| this.edit_tls_profile(None, window, cx))))
            .when(self.snapshot.tls_profiles.is_empty(), |this|this.child(Label::new(tr("No custom profiles. Requests use normal certificate verification.")).text_sm()))
            .children(self.snapshot.tls_profiles.iter().enumerate().map(|(index,profile)| {
                let edit=profile.clone(); let validate=profile.clone(); let toggle=profile.clone();let delete=profile.clone();
                ListItem::new(("tls-profile",index)).w_full().child(
                    h_flex().w_full().min_w_0().gap_2().items_center()
                        .child(v_flex().flex_1().min_w_0()
                            .child(Label::new(profile.name.clone()).truncate())
                            .child(Label::new(profile.origin.clone()).text_xs().truncate()))
                        .child(Switch::new(("tls-enabled",index)).checked(profile.enabled)
                            .on_click(cx.listener(move |this,enabled:&bool,_,cx| {
                                let mut profile=toggle.clone();profile.enabled= *enabled;this.queue_gui_intent(GuiIntent::SaveTlsProfile{profile},cx);
                            })))
                        .child(Button::new(("tls-check",index)).small().label(tr("Check"))
                            .on_click(cx.listener(move |this,_,_,cx| {this.queue_gui_intent(GuiIntent::ValidateTlsProfile{profile:validate.clone()},cx);})))
                        .child(Button::new(("tls-edit",index)).small().label(tr("Edit"))
                            .on_click(cx.listener(move |this,_,window,cx| this.edit_tls_profile(Some(edit.clone()),window,cx))))
                        .child(Button::new(("tls-delete",index)).small().ghost().icon(IconName::Delete).tooltip(tr("Delete TLS profile"))
                            .on_click(cx.listener(move |this,_,_,cx| this.confirm_delete_tls_profile(delete.clone(),cx)))))
            }))
    }

    fn confirm_delete_tls_profile(&self, profile: TlsProfile, cx: &mut Context<Self>) {
        let view = cx.entity();
        self.open_deferred_confirmation(cx,move |dialog,_,_|{
            let view=view.clone();
            dialog.title(format!("Delete {}?",profile.name))
                .child(Label::new("Certificate files will not be deleted. Requests referencing this profile will fail until you explicitly choose a replacement or normal TLS.").whitespace_normal())
                .confirm().button_props(DialogButtonProps::default().show_cancel(true).ok_text(tr("Delete profile")).cancel_text(tr("Cancel")))
                .on_ok(move |_,_,cx|view.update(cx,|this,cx|this.queue_gui_intent(GuiIntent::DeleteTlsProfile{id:profile.id},cx)))
        });
    }
    pub(super) fn request_tls_profile_label(&self) -> String {
        let ProtocolDefinition::Http(http) = &self.active_request().definition.protocol else {
            return "Not available".into();
        };
        tls_selection_label(http.tls_profile.as_ref(), &self.snapshot.tls_profiles)
    }
    pub(super) fn select_request_tls_profile(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select_tls_for_request(self.rest.active_request_id.clone(), window, cx);
    }
    pub(super) fn select_tls_for_request(&mut self, request_id: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(request) = self.snapshot.sidebar.requests.iter().find(|r| r.id == request_id) else {
            self.set_local_error_message("Create or save the request before selecting certificates", cx);
            return;
        };
        let selection = match &request.definition.protocol {
            ProtocolDefinition::Http(http) => http.tls_profile.clone(),
            ProtocolDefinition::Mqtt(mqtt) => mqtt.tls_profile.clone(),
            ProtocolDefinition::Tcp(tcp) => tcp.tls_profile.clone(),
            _ => return,
        };
        let mut choices = vec![("System trust / no client certificate".to_string(), None)];
        choices.extend(
            self.snapshot
                .tls_profiles
                .iter()
                .filter(|p| p.enabled)
                .map(|p| {
                    (
                        format!("{} - {}", p.name, p.origin),
                        Some(TlsProfileRef::Profile { id: p.id }),
                    )
                }),
        );
        let selected = choices
            .iter()
            .position(|(_, candidate)| *candidate == selection);
        // A missing profile must not silently become the first (normal TLS) option.
        if selected.is_none() {
            choices.push((
                "Unavailable profile - choose a replacement".into(),
                selection.clone(),
            ));
        }
        let selected = selected.unwrap_or(choices.len() - 1);
        let input = cx.new(|cx| {
            SelectState::new(
                choices
                    .iter()
                    .map(|(label, _)| label.clone())
                    .collect::<Vec<_>>(),
                Some(IndexPath::default().row(selected)),
                window,
                cx,
            )
        });
        let view = cx.entity();
        self.open_deferred_confirmation(cx,move |dialog,window,_|{
            let apply=view.clone();let input_save=input.clone();let choices=choices.clone();let request_id=request_id.clone();
            let layout=ui_layout::DialogLayout::new(window.viewport_size(),px(640.));
            layout.frame(dialog).title(tr("Request TLS profile"))
                .child(layout.content().child(Select::new(&input).w_full()))
                .child(Label::new("Raw TCP requires tcps://host:port to enable TLS. MQTTS uses mqtts://host[:port]; MQTT over WSS uses its https://host[:port] handshake scope. Scope and port must match. Save to persist selection; reconnect to apply. Insecure overrides are rejected.").text_sm().whitespace_normal())
                .confirm().button_props(DialogButtonProps::default().show_cancel(true).ok_text(tr("Apply")).cancel_text(tr("Cancel")))
                .on_ok(move |_,_,cx|{
                    let selection=input_save.read(cx).selected_value().and_then(|label|choices.iter().find(|(name,_)|name==label)).map(|(_,selection)|selection.clone());
                    apply.update(cx,|this,cx|match selection {
                        Some(selection)=>this.queue_gui_intent(GuiIntent::SetRequestTlsProfile{request_id:request_id.clone(),selection},cx),
                        None=>false,
                    })
                })
        });
    }
}

fn tls_selection_label(selection: Option<&TlsProfileRef>, profiles: &[TlsProfile]) -> String {
    match selection {
        None => "System trust / no client certificate".into(),
        Some(TlsProfileRef::Unavailable) => "Unavailable profile - select a replacement".into(),
        Some(TlsProfileRef::Profile { id }) => profiles
            .iter()
            .find(|p| p.id == *id)
            .map(|p| {
                if p.enabled {
                    p.name.clone()
                } else {
                    format!("{} (disabled)", p.name)
                }
            })
            .unwrap_or_else(|| "Missing profile - select a replacement".into()),
    }
}
