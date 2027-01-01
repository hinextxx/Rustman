use super::*;

#[derive(Clone)]
struct ProfileEditor {
    id: TlsProfileId,
    name: Entity<InputState>,
    origin: Entity<InputState>,
    ca: Entity<InputState>,
    cert: Entity<InputState>,
    key: Entity<InputState>,
    enabled: Entity<bool>,
}
impl ProfileEditor {
    fn profile(&self, cx: &App) -> Result<TlsProfile, String> {
        let value = |input: &Entity<InputState>| input.read(cx).value().trim().to_string();
        let cert = value(&self.cert);
        let key = value(&self.key);
        let ca = value(&self.ca);
        if cert.is_empty() != key.is_empty() {
            return Err("Choose both a client certificate and private key".into());
        }
        let profile = TlsProfile {
            id: self.id,
            name: value(&self.name),
            origin: rustman_application::protocol::tls_profile_origin(&value(&self.origin))
                .map_err(str::to_string)?,
            enabled: *self.enabled.read(cx),
            ca_file: (!ca.is_empty()).then_some(ca),
            client: (!cert.is_empty()).then_some(TlsClientFiles {
                certificate_file: cert,
                private_key_file: key,
            }),
        };
        rustman_application::tls::validate_profiles(std::slice::from_ref(&profile))
            .map_err(str::to_string)?;
        Ok(profile)
    }
}
impl RustmanAppView {
    pub(super) fn edit_tls_profile(
        &mut self,
        profile: Option<TlsProfile>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut input = |cx: &mut Context<Self>, value: String, placeholder: &str| {
            cx.new(|cx| {
                InputState::new(window, cx)
                    .default_value(value)
                    .placeholder(placeholder.to_string())
            })
        };
        let form = ProfileEditor {
            id: profile.as_ref().map(|p| p.id).unwrap_or_default(),
            name: input(
                cx,
                profile.as_ref().map(|p| p.name.clone()).unwrap_or_default(),
                "Local TLS profile",
            ),
            origin: input(
                cx,
                profile
                    .as_ref()
                    .map(|p| p.origin.clone())
                    .unwrap_or_default(),
                "https://localhost:8443",
            ),
            ca: input(
                cx,
                profile
                    .as_ref()
                    .and_then(|p| p.ca_file.clone())
                    .unwrap_or_default(),
                "Optional CA bundle (.pem)",
            ),
            cert: input(
                cx,
                profile
                    .as_ref()
                    .and_then(|p| p.client.as_ref())
                    .map(|p| p.certificate_file.clone())
                    .unwrap_or_default(),
                "Optional client certificate chain (.pem)",
            ),
            key: input(
                cx,
                profile
                    .as_ref()
                    .and_then(|p| p.client.as_ref())
                    .map(|p| p.private_key_file.clone())
                    .unwrap_or_default(),
                "Unencrypted PKCS#8 private key (.pem)",
            ),
            enabled: cx.new(|_| profile.as_ref().is_none_or(|p| p.enabled)),
        };
        let view = cx.entity();
        self.open_deferred_confirmation(cx,move |dialog,window,cx|{
            let layout=ui_layout::DialogLayout::new(window.viewport_size(),px(700.));
            let save=form.clone();let validate=form.clone();let save_view=view.clone();let check_view=view.clone();let enabled=form.enabled.clone();
            let mut fields=layout.content().gap(WORKSPACE_GAP)
                .child(Label::new(tr("Profile name"))).child(Input::new(&form.name).w_full())
                .child(Label::new(tr("TLS scope (scheme, host and port)"))).child(Input::new(&form.origin).w_full())
                .child(Label::new(tr(TLS_SCOPE_HELP)).text_sm().whitespace_normal());
            for (id,label,input) in [("tls-ca-file","Private CA bundle",&form.ca),("tls-cert-file","Client certificate chain",&form.cert),("tls-key-file","Client private key",&form.key)] {
                let view=view.clone();let target=input.clone();
                fields=fields.child(Label::new(label)).child(h_flex().w_full().gap_2().items_center()
                    .child(div().flex_1().min_w_0().child(Input::new(input).w_full()))
                    .child(Button::new(id).label(tr("Choose file")).on_click(move |_,_,cx|view.update(cx,|this,cx|this.prompt_tls_file(target.clone(),cx)))));
            }
            fields=fields.child(h_flex().items_center().gap_2()
                .child(Switch::new("tls-profile-enabled").checked(*form.enabled.read(cx)).on_click(move |checked,window,cx|{enabled.update(cx,|state,cx|{*state= *checked;cx.notify();});window.refresh();}))
                .child(Label::new(tr("Enabled"))))
                .child(Label::new("Only file paths are saved; certificate and private-key contents are not copied into the workspace. Checks validate PEM and key pairing, not remote server trust. Save persists immediately; close when finished.").text_sm().whitespace_normal())
                .child(Button::new("validate-tls-profile").label(tr("Check PEM files")).on_click(move |_,_,cx|{
                    let profile=validate.profile(cx);check_view.update(cx,|this,cx|match profile {
                        Ok(profile)=>{this.queue_gui_intent(GuiIntent::ValidateTlsProfile{profile},cx);}
                        Err(error)=>this.set_local_error_message(error,cx),
                    });
                }));
            layout.frame(dialog).title(tr("TLS certificate profile"))
                .child(layout.scrolling_form(px(520.)).child(fields))
                .confirm().button_props(DialogButtonProps::default().show_cancel(true).ok_text(tr("Save profile")).cancel_text(tr("Close")))
                .on_ok(move |_,_,cx|{
                    let profile=save.profile(cx);save_view.update(cx,|this,cx|match profile {
                        Ok(profile)=>{this.queue_gui_intent(GuiIntent::SaveTlsProfile{profile},cx);}
                        Err(error)=>this.set_local_error_message(error,cx),
                    });
                    false
                })
        });
    }
    pub(in crate::gui::views::app_view) fn prompt_tls_file(
        &mut self,
        input: Entity<InputState>,
        cx: &mut Context<Self>,
    ) {
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Choose a PEM file".into()),
        });
        cx.spawn(async move |this, cx| {
            let result = picker.await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(Ok(Some(paths))) => {
                    if let Some(path) = paths.first() {
                        let path = path.to_string_lossy().into_owned();
                        let _ = cx.update_window(this.window_handle, |_, window, cx| {
                            input.update(cx, |state, cx| state.set_value(path, window, cx))
                        });
                    }
                }
                Ok(Ok(None)) => {}
                _ => this.set_local_error_message("Could not select the certificate file", cx),
            });
        })
        .detach();
    }
}
