use super::*;
use gpui_kit::component::{dialog::DialogButtonProps, input::Input, label::Label, select::Select};

impl RustmanAppView {
    pub(super) fn open_opcua_security(&self, window: &mut Window, cx: &mut Context<Self>) {
        let settings = &self.industrial.opcua_security;
        let policy = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(vec!["None", "Basic256Sha256"]),
                Some(
                    IndexPath::default().row(usize::from(
                        settings
                            .get("security_policy")
                            .is_some_and(|value| value == "Basic256Sha256"),
                    )),
                ),
                window,
                cx,
            )
        });
        let mode_index = match settings.get("security_mode").map(String::as_str) {
            Some("Sign") => 1,
            Some("SignAndEncrypt") => 2,
            _ => 0,
        };
        let mode = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(vec!["None", "Sign", "SignAndEncrypt"]),
                Some(IndexPath::default().row(mode_index)),
                window,
                cx,
            )
        });
        let paths = [
            ("pki_dir", "Trusted PKI directory"),
            ("certificate_path", "Client certificate path"),
            ("private_key_path", "Client private key path"),
        ]
        .into_iter()
        .map(|(key, label)| {
            (
                key,
                label,
                cx.new(|cx| {
                    InputState::new(window, cx)
                        .default_value(settings.get(key).cloned().unwrap_or_default())
                        .localized_placeholder("Absolute path", window, cx)
                }),
            )
        })
        .collect::<Vec<_>>();
        let view = cx.entity();
        self.open_deferred_confirmation(cx, move |dialog, window, _| {
            let layout = ui_layout::DialogLayout::new(window.viewport_size(), px(620.));
            let (policy_save, mode_save, paths_save, view) = (policy.clone(), mode.clone(), paths.clone(), view.clone());
            layout.frame(dialog).title(tr("OPC UA security"))
                .child(layout.scrolling_form(px(480.)).gap_3()
                    .child(Label::new("None is unencrypted. Secure modes verify the server certificate against the trusted PKI directory; automatic trust is never enabled.").text_sm().whitespace_normal())
                    .child(Label::new("PKI and identity file paths are saved; file contents are not copied. OPC UA username/password inputs are kept only by this client view and are not cleared by API Key/OAuth session clearing. Restart removes these inputs.").text_sm().whitespace_normal())
                    .child(Label::new(tr("Security policy"))).child(Select::new(&policy).w_full())
                    .child(Label::new(tr("Message security"))).child(Select::new(&mode).w_full())
                    .children(paths.iter().map(|(_,label,input)|v_flex().gap_1().child(Label::new(*label)).child(Input::new(input)))))
                .confirm().button_props(DialogButtonProps::default().show_cancel(true).ok_text(tr("Apply")).cancel_text(tr("Cancel")))
                .on_ok(move |_,_,cx|view.update(cx, |this,cx|{
                    let policy = *policy_save.read(cx).selected_value().unwrap_or(&"None");
                    let mode = *mode_save.read(cx).selected_value().unwrap_or(&"None");
                    if (policy == "None") != (mode == "None") { this.set_local_error_message("Select None for both fields or a secure policy with Sign / SignAndEncrypt",cx); return false; }
                    let mut settings = std::collections::BTreeMap::from([("security_policy".into(),policy.into()),("security_mode".into(),mode.into())]);
                    for (key,_,input) in &paths_save {
                        let value = input.read(cx).value().trim().to_string();
                        if policy != "None" && !std::path::Path::new(&value).is_absolute() { this.set_local_error_message("Secure OPC UA requires absolute PKI, certificate and key paths",cx); return false; }
                        if !value.is_empty() { settings.insert((*key).into(),value); }
                    }
                    this.industrial.opcua_security = settings;
                    this.schedule_gui_session_save(cx);
                    true
                }))
        });
    }
}
