//! Compact GPUI Kit security authoring; secret fields never enter a request snapshot.
use super::*;
use gpui_kit::component::{dialog::DialogButtonProps, label::Label, WindowExt};
use rustman_application::{
    domain::{
        request::{NatsAuthenticationKind, NatsCredentialRef, NatsSecuritySelection},
        tls::TlsProfileRef,
        CredentialId, TlsProfileId,
    },
    protocol::{nats::NatsAuthentication, nats_tls_origin},
};

const MODES: [&str; 5] = [
    "Plaintext (no credentials)",
    "TLS - anonymous",
    "TLS - token",
    "TLS - username/password",
    "TLS - NKey",
];

struct SecurityForm {
    mode: Entity<SelectState<Vec<&'static str>>>,
    profile: Entity<SelectState<Vec<String>>>,
    choices: Vec<(String, Option<TlsProfileId>)>,
    username: Entity<InputState>,
    secret: Entity<InputState>,
    stored: bool,
    error: String,
}

impl SecurityForm {
    fn mode(&self, cx: &App) -> usize {
        self.mode
            .read(cx)
            .selected_value()
            .and_then(|value| MODES.iter().position(|mode| mode == value))
            .unwrap_or(0)
    }
    fn clear(&self, window: &mut Window, cx: &mut Context<Self>) {
        for input in [&self.username, &self.secret] {
            input.update(cx, |state, cx| state.set_value("", window, cx));
        }
    }

    fn preferred_height(&self, cx: &App) -> Pixels {
        let height = match self.mode(cx) {
            0 => 140.,
            1 => 210.,
            3 => 380.,
            _ => 300.,
        };
        px(height + if self.error.is_empty() { 0. } else { 48. })
    }
}

impl Render for SecurityForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mode = self.mode(cx);
        v_flex().w_full().min_w_0().gap(WORKSPACE_GAP)
            .child(Label::new(tr("Connection security")))
            .child(Select::new(&self.mode).w_full())
            .when(mode > 0, |form| form
                .child(Label::new(tr("TLS profile - exact NATS origin")))
                .child(Select::new(&self.profile).w_full())
                .child(Label::new("Use tls://IP:port. Create a matching profile with an explicit CA in Settings. An optional client certificate enables mutual TLS. No system-trust or plaintext fallback.").text_sm().whitespace_normal()))
            .when(mode == 3, |form| form.child(Label::new(tr("Username (session only)"))).child(Input::new(&self.username).w_full()))
            .when(mode >= 2, |form| form
                .child(Label::new(if mode == 4 { "NKey seed (session only)" } else if mode == 3 { "Password (session only)" } else { "Token (session only)" }))
                .child(Input::new(&self.secret).mask_toggle().w_full())
                .child(Label::new(if self.stored { "A value is available in this session. Leave fields empty to keep it only when method and origin are unchanged; re-enter to replace." } else { "Enter a session-only value. Save keeps references, never credentials. Re-enter after reopening the app." }).text_sm().whitespace_normal()))
            .when(mode == 0, |form| form.child(Label::new("Only nats://IP:port is accepted without TLS. Applying this mode clears the selected credentials; the endpoint is never rewritten or sent automatically.").text_sm().whitespace_normal()))
            .when(!self.error.is_empty(), |form| form.child(Label::new(self.error.clone()).text_color(cx.theme().danger).text_sm().whitespace_normal()))
    }
}

impl NatsWorkspace {
    pub(super) fn credential_missing(&self) -> bool {
        self.security
            .as_ref()
            .and_then(|selection| selection.authentication.as_ref())
            .is_some_and(|reference| !self.service.credentials().available(reference))
    }
    pub(super) fn security_summary(&self) -> &'static str {
        if self
            .security
            .as_ref()
            .is_some_and(|selection| match selection.tls_profile {
                TlsProfileRef::Unavailable => true,
                TlsProfileRef::Profile { id } => !self.tls_profiles.iter().any(|profile| {
                    profile.id == id && profile.enabled && profile.ca_file.is_some()
                }),
            })
        {
            "TLS profile unavailable - choose an explicit local NATS profile in Security."
        } else if self.credential_missing() {
            "Session credentials unavailable - open Security to re-enter. Save contains references only."
        } else if self.security.is_some() {
            "Experimental Core - explicit scoped TLS; session-only credentials. No DNS, automatic reconnect or JetStream."
        } else {
            "Experimental Core - trusted peers only. Plaintext nats://IP:port; configure Security for tls://IP:port."
        }
    }
    pub(super) fn forget_credential(&mut self, cx: &mut Context<Self>) {
        if let Some(reference) = self
            .security
            .as_ref()
            .and_then(|selection| selection.authentication.as_ref())
        {
            match self.service.credentials().clear(reference.id) {
                Ok(()) => {
                    self.disconnect(cx);
                    self.status =
                        "Session credential forgotten; saved references are unchanged".into();
                }
                Err(error) => self.status = error,
            }
        }
        cx.notify();
    }
    pub(in crate::gui::views::app_view) fn clear_session_credentials(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        self.service.credentials().clear_all()?;
        if self
            .security
            .as_ref()
            .and_then(|security| security.authentication.as_ref())
            .is_some()
        {
            self.disconnect(cx);
            self.status = "NATS session credentials cleared".into();
        }
        cx.notify();
        Ok(())
    }

    pub(super) fn open_security(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        let original = self.security.clone();
        let selected_mode = match original.as_ref().map(|security| {
            security
                .authentication
                .as_ref()
                .map(|reference| reference.kind)
        }) {
            None => 0,
            Some(None) => 1,
            Some(Some(NatsAuthenticationKind::Token)) => 2,
            Some(Some(NatsAuthenticationKind::UserPassword)) => 3,
            Some(Some(NatsAuthenticationKind::NKey)) => 4,
        };
        let mut choices = vec![("Choose a local TLS profile".to_string(), None)];
        choices.extend(
            self.tls_profiles
                .iter()
                .filter(|profile| {
                    profile.enabled
                        && profile.ca_file.is_some()
                        && nats_tls_origin(&profile.origin).is_ok()
                })
                .map(|profile| {
                    (
                        format!("{} - {}", profile.name, profile.origin),
                        Some(profile.id),
                    )
                }),
        );
        let selected_profile =
            original
                .as_ref()
                .and_then(|selection| match selection.tls_profile {
                    TlsProfileRef::Profile { id } => Some(id),
                    _ => None,
                });
        let selected_profile = choices
            .iter()
            .position(|(_, id)| id.is_some() && *id == selected_profile)
            .unwrap_or(0);
        let mode = cx.new(|cx| {
            SelectState::new(
                MODES.to_vec(),
                Some(IndexPath::new(selected_mode)),
                window,
                cx,
            )
        });
        let profile = cx.new(|cx| {
            SelectState::new(
                choices
                    .iter()
                    .map(|(name, _)| name.clone())
                    .collect::<Vec<_>>(),
                Some(IndexPath::new(selected_profile)),
                window,
                cx,
            )
        });
        let username = cx.new(|cx| InputState::new(window, cx).localized_placeholder("Username", window, cx));
        let secret = cx.new(|cx| {
            InputState::new(window, cx)
                .localized_placeholder("Not saved; literal value only", window, cx)
                .masked(true)
        });
        let form = cx.new(|cx| {
            cx.observe(&mode, |_, _, cx| cx.notify()).detach();
            cx.subscribe_in(
                &mode,
                window,
                |form: &mut SecurityForm, _, _: &SelectEvent<Vec<&'static str>>, window, cx| {
                    form.clear(window, cx);
                    form.error.clear();
                    cx.notify();
                    window.refresh();
                },
            )
            .detach();
            cx.subscribe_in(
                &profile,
                window,
                |form: &mut SecurityForm, _, _: &SelectEvent<Vec<String>>, window, cx| {
                    form.clear(window, cx);
                    form.error.clear();
                    cx.notify();
                    window.refresh();
                },
            )
            .detach();
            SecurityForm {
                mode,
                profile,
                choices,
                username,
                secret,
                stored: !self.credential_missing() && selected_mode >= 2,
                error: String::new(),
            }
        });
        let view = cx.entity();
        let request = self.id.clone();
        let endpoint = self.url.read(cx).value().to_string();
        super::super::command_admission::defer_window_operation(
            window.window_handle(),
            cx,
            move |window, cx| {
                window.open_alert_dialog(cx, move |dialog, window, cx| {
                    let layout = ui_layout::DialogLayout::new(window.viewport_size(), px(620.));
                    let apply = view.clone();
                    let form_apply = form.clone();
                    let form_close = form.clone();
                    let request = request.clone();
                    let endpoint = endpoint.clone();
                    let original = original.clone();
                    layout
                        .frame(dialog)
                        .title(tr("NATS security"))
                        .child(
                            layout
                                .scrolling_form(form.read(cx).preferred_height(cx))
                                .child(form.clone()),
                        )
                        .confirm()
                        .button_props(
                            DialogButtonProps::default()
                                .show_cancel(true)
                                .ok_text(tr("Apply"))
                                .cancel_text(tr("Cancel")),
                        )
                        .on_ok(move |_, window, cx| {
                            let result = apply.update(cx, |view, cx| {
                                if view.busy()
                                    || view.id != request
                                    || view.url.read(cx).value().as_ref() != endpoint
                                    || view.security != original
                                {
                                    return Err(
                                        "Request changed; close and reopen Security".to_string()
                                    );
                                }
                                let result = view.apply_security(form_apply.read(cx), cx);
                                cx.notify();
                                result
                            });
                            match result {
                                Ok(()) => {
                                    form_apply.update(cx, |form, cx| form.clear(window, cx));
                                    true
                                }
                                Err(error) => {
                                    form_apply.update(cx, |form, cx| {
                                        form.error = error;
                                        cx.notify();
                                    });
                                    window.refresh();
                                    false
                                }
                            }
                        })
                        .on_close(move |_, window, cx| {
                            form_close.update(cx, |form, cx| form.clear(window, cx))
                        })
                });
            },
        );
    }

    fn apply_security(&mut self, form: &SecurityForm, cx: &App) -> Result<(), String> {
        let mode = form.mode(cx);
        let previous = self
            .security
            .as_ref()
            .and_then(|security| security.authentication.clone());
        let credentials = self.service.credentials();
        let selection = if mode == 0 {
            None
        } else {
            let id = form
                .profile
                .read(cx)
                .selected_value()
                .and_then(|name| form.choices.iter().find(|(label, _)| label == name))
                .and_then(|(_, id)| *id)
                .ok_or("Choose a local NATS TLS profile with a CA")?;
            let endpoint = self
                .context
                .resolve(self.url.read(cx).value().as_ref())
                .map_err(|_| "Could not resolve NATS endpoint")?;
            let origin = nats_tls_origin(&endpoint)?.to_string();
            let profile = self
                .tls_profiles
                .iter()
                .find(|profile| profile.id == id && profile.enabled && profile.ca_file.is_some())
                .ok_or("TLS profile is unavailable")?;
            if profile.origin != origin {
                return Err(
                    "TLS profile origin does not match the current tls://IP:port endpoint".into(),
                );
            }
            let authentication = if mode >= 2 {
                let kind = match mode {
                    2 => NatsAuthenticationKind::Token,
                    3 => NatsAuthenticationKind::UserPassword,
                    _ => NatsAuthenticationKind::NKey,
                };
                let reference = previous
                    .as_ref()
                    .filter(|reference| reference.kind == kind && reference.origin == origin)
                    .cloned()
                    .unwrap_or_else(|| NatsCredentialRef {
                        id: CredentialId::new(),
                        kind,
                        origin,
                    });
                let secret = form.secret.read(cx).value().to_string();
                let username = form.username.read(cx).value().to_string();
                if secret.is_empty() && username.is_empty() && credentials.available(&reference) {
                } else {
                    let value = match kind {
                        NatsAuthenticationKind::Token => NatsAuthentication::Token(secret.into()),
                        NatsAuthenticationKind::UserPassword => NatsAuthentication::UserPassword {
                            username: username.into(),
                            password: secret.into(),
                        },
                        NatsAuthenticationKind::NKey => {
                            NatsAuthentication::NKey(secret.trim().to_string().into())
                        }
                    };
                    credentials.set(reference.clone(), value)?;
                }
                Some(reference)
            } else {
                None
            };
            Some(NatsSecuritySelection {
                tls_profile: TlsProfileRef::Profile { id },
                authentication,
            })
        };
        if let Some(old) = previous {
            if selection
                .as_ref()
                .and_then(|value| value.authentication.as_ref())
                .is_none_or(|next| next.id != old.id)
            {
                credentials.clear(old.id)?;
            }
        }
        self.security = selection;
        self.status =
            "Security configured - Save persists references only; Connect is explicit".into();
        Ok(())
    }
}
