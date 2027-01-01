//! Temporary GPUI Kit controls. Masking blocks Copy and Cut in both ACL inputs.
use super::*;
use gpui_kit::component::{dialog::DialogButtonProps, label::Label, WindowExt};

const MODES: [&str; 3] = [
    "Plaintext without credentials",
    "TLS without ACL",
    "TLS with session ACL",
];

struct Fields {
    username: Entity<InputState>,
    password: Entity<InputState>,
}

#[derive(Clone)]
struct ProfileChoice {
    title: String,
    id: Option<TlsProfileId>,
}

impl gpui_kit::component::select::SelectItem for ProfileChoice {
    type Value = Option<TlsProfileId>;

    fn title(&self) -> SharedString {
        self.title.clone().into()
    }

    fn value(&self) -> &Self::Value {
        &self.id
    }
}

pub(in crate::gui::views::app_view::redis) struct SecurityForm {
    mode: Entity<SelectState<Vec<LocalizedOption>>>,
    profile: Entity<SelectState<Vec<ProfileChoice>>>,
    profiles: Vec<TlsProfile>,
    fields: Option<Fields>,
    stored: Option<TlsProfileId>,
    error: String,
    #[cfg(all(debug_assertions, target_os = "macos", not(feature = "acceptance")))]
    dialog_id: Option<gpui_kit::component::dialog::DialogId>,
}

impl SecurityForm {
    pub(super) fn mode(&self, cx: &App) -> Option<usize> {
        let selected = self.mode.read(cx).selected_value()?;
        MODES.iter().position(|mode| mode == selected)
    }

    pub(super) fn profile(&self, cx: &App) -> Option<&TlsProfile> {
        let id = self.profile.read(cx).selected_value().copied().flatten()?;
        self.profiles.iter().find(|profile| profile.id == id)
    }

    pub(super) fn authentication(&self, cx: &App) -> Option<RedisAuthentication> {
        let fields = self.fields.as_ref()?;
        let username = fields.username.read(cx).value();
        let password = fields.password.read(cx).value();
        if username.is_empty() && password.is_empty() {
            return None;
        }
        Some(RedisAuthentication::UserPassword {
            username: username.to_string().into(),
            password: password.to_string().into(),
        })
    }

    fn clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(fields) = &self.fields {
            for field in [&fields.username, &fields.password] {
                field.update(cx, |input, cx| input.set_value("", window, cx));
            }
        }
        self.error.clear();
        cx.notify();
        window.refresh();
    }

    pub(in crate::gui::views::app_view::redis) fn revoke(&mut self, cx: &mut Context<Self>) {
        self.fields = None;
        self.error = tr("Redis session changed. Reopen Security.").into();
        cx.notify();
    }

    fn height(&self, cx: &App) -> Pixels {
        let body = match self.mode(cx) {
            Some(2) => 410.,
            Some(1) => 235.,
            _ => 145.,
        };
        px(body + if self.error.is_empty() { 0. } else { 55. })
    }
}

impl Render for SecurityForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mode = self.mode(cx);
        let stored = self
            .profile(cx)
            .is_some_and(|profile| self.stored == Some(profile.id));
        v_flex().w_full().min_w_0().gap(WORKSPACE_GAP)
            .child(Label::new(tr("Connection security")))
            .child(Select::new(&self.mode).w_full())
            .when(mode == Some(0), |form| form.child(Label::new(tr("Only redis://IP:port/db is allowed. Applying plaintext clears the selected ACL credentials.")).text_sm().whitespace_normal()))
            .when(matches!(mode, Some(1 | 2)), |form| form
                .child(Label::new(tr("TLS profile for this Redis origin")))
                .child(Select::new(&self.profile).w_full())
                .child(Label::new(tr("Use rediss://IP:port/db. In Settings, add a profile for rediss://IP:port with an explicit CA. A client certificate is optional.")).text_sm().whitespace_normal()))
            .when_some(self.fields.as_ref().filter(|_| mode == Some(2)), |form,fields| form
                .child(Label::new(tr("Username (session only)")))
                .child(Input::new(&fields.username).w_full())
                .child(Label::new(tr("Password (session)")))
                .child(Input::new(&fields.password).w_full())
                .child(Label::new(if stored {
                    tr("Leave both fields empty to keep the current session credentials.")
                } else {
                    tr("Enter both fields for this session. Only references are saved.")
                }).text_sm().whitespace_normal()))
            .when(!self.error.is_empty(), |form| form.child(
                Label::new(self.error.clone()).text_color(cx.theme().danger).whitespace_normal()))
    }
}

impl RedisWorkspace {
    pub(in crate::gui::views::app_view::redis) fn open_security(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy()
            || self.pending.is_some()
            || self
                .security_form
                .as_ref()
                .and_then(WeakEntity::upgrade)
                .is_some()
        {
            return;
        }
        let request = self.id.clone();
        let generation = self.credential_generation;
        let endpoint = self.url.read(cx).value().to_string();
        let resolved = self.context.resolve(&endpoint).ok().filter(|value| {
            rustman_application::protocol::redis::validate_endpoint(value, 2000).is_ok()
        });
        let origin = resolved
            .as_deref()
            .and_then(|url| redis_tls_origin(url).ok());
        let profiles: Vec<_> = self
            .tls_profiles
            .iter()
            .filter(|profile| usable(profile) && Some(&profile.origin) == origin.as_ref())
            .cloned()
            .collect();
        let mut choices = vec![ProfileChoice {
            title: tr("Choose a Redis TLS profile with a CA").to_owned(),
            id: None,
        }];
        choices.extend(profiles.iter().map(|profile| ProfileChoice {
            title: format!("{} · {}", profile.name, profile.origin),
            id: Some(profile.id),
        }));
        let previous = self.security.as_ref().and_then(selected_profile);
        let selected = profiles
            .iter()
            .position(|profile| Some(profile.id) == previous)
            .map_or(0, |row| row + 1);
        let stored = if self.credential_available()
            && self
                .credential()
                .is_some_and(|old| Some(&old.origin) == origin.as_ref())
        {
            previous
        } else {
            None
        };
        let index = if self.credential().is_some() {
            2
        } else if self.security.is_some() || origin.is_some() {
            1
        } else {
            0
        };
        let mode = cx.new(|cx| {
            SelectState::new(
                MODES.map(LocalizedOption).to_vec(),
                Some(IndexPath::new(index)),
                window,
                cx,
            )
        });
        let profile =
            cx.new(|cx| SelectState::new(choices, Some(IndexPath::new(selected)), window, cx));
        let form = cx.new(|cx| {
            cx.subscribe_in(
                &mode,
                window,
                |form: &mut SecurityForm, _, _: &SelectEvent<Vec<LocalizedOption>>, window, cx| {
                    form.clear(window, cx);
                },
            )
            .detach();
            cx.subscribe_in(
                &profile,
                window,
                |form: &mut SecurityForm, _, _: &SelectEvent<Vec<ProfileChoice>>, window, cx| {
                    form.clear(window, cx);
                },
            )
            .detach();
            SecurityForm {
                mode,
                profile,
                profiles,
                stored,
                fields: Some(Fields {
                    username: cx.new(|cx| InputState::new(window, cx).masked(true)),
                    password: cx.new(|cx| InputState::new(window, cx).masked(true)),
                }),
                error: String::new(),
                #[cfg(all(debug_assertions, target_os = "macos", not(feature = "acceptance")))]
                dialog_id: None,
            }
        });
        self.security_form = Some(form.downgrade());
        let editor = cx.entity();
        super::super::super::command_admission::defer_window_operation(
            window.window_handle(),
            cx,
            move |window, cx| {
                #[cfg(all(debug_assertions, target_os = "macos", not(feature = "acceptance")))]
                let diagnostic = form.clone();
                let _id = window.open_alert_dialog(cx, move |dialog, window, cx| {
                    let layout = ui_layout::DialogLayout::new(window.viewport_size(), px(600.));
                    let apply = editor.clone();
                    let request = request.clone();
                    let endpoint = endpoint.clone();
                    let resolved = resolved.clone();
                    let submit = form.clone();
                    let close = form.clone();
                    layout
                        .frame(dialog)
                        .title(tr("Redis security"))
                        .child(
                            layout
                                .scrolling_form(form.read(cx).height(cx))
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
                                if resolved.is_none() {
                                    return Err(tr("Check the Redis endpoint").to_owned());
                                }
                                if view.busy()
                                    || view.pending.is_some()
                                    || view.id != request
                                    || view.credential_generation != generation
                                    || view.url.read(cx).value().as_ref() != endpoint
                                    || view.context.resolve(&endpoint).ok() != resolved
                                {
                                    return Err(
                                        tr("Redis session changed. Reopen Security.").to_owned()
                                    );
                                }
                                view.apply_security(submit.read(cx), cx)?;
                                cx.notify();
                                Ok(())
                            });
                            if let Err(error) = result {
                                submit.update(cx, |form, cx| {
                                    form.error = error;
                                    cx.notify();
                                });
                                window.refresh();
                                return false;
                            }
                            submit.update(cx, |form, cx| form.clear(window, cx));
                            true
                        })
                        .on_close(move |_, window, cx| {
                            close.update(cx, |form, cx| form.clear(window, cx))
                        })
                });
                #[cfg(all(debug_assertions, target_os = "macos", not(feature = "acceptance")))]
                diagnostic.update(cx, |state, _| state.dialog_id = Some(_id));
            },
        );
    }

    // Called only by the fixed background exercise on its disposable fourth launch.
    #[cfg(all(debug_assertions, target_os = "macos", not(feature = "acceptance")))]
    pub(in crate::gui::views::app_view) fn exercise_security(
        &mut self,
        step: u8,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        if self.busy()
            || self.security.is_some()
            || self.id.is_some()
            || self.dirty(cx)
            || self.pending.is_some()
            || self.credential_available()
        {
            return Err("redis-state");
        }
        if step == 3 {
            self.open_security(window, cx);
            return Ok(());
        }
        if step == 7 {
            return Ok(());
        }
        let form = self
            .security_form
            .as_ref()
            .and_then(WeakEntity::upgrade)
            .ok_or("redis-form")?;
        form.update(cx, |form, cx| {
            let id = form.dialog_id.ok_or("redis-dialog")?;
            let fields = form.fields.as_ref().ok_or("redis-controls")?;
            if !fields.username.read(cx).presentation().is_masked()
                || !fields.password.read(cx).presentation().is_masked()
                || form.authentication(cx).is_some()
                || form.profile(cx).is_some()
            {
                return Err("redis-input");
            }
            match (step, form.mode(cx)) {
                (4, Some(0)) | (5, Some(2)) => {
                    let next = if step == 4 { 2 } else { 1 };
                    form.mode.update(cx, |mode, cx| {
                        mode.set_selected_index(Some(IndexPath::new(next)), window, cx)
                    });
                    cx.notify();
                    window.refresh();
                }
                (6, Some(1)) => {
                    form.clear(window, cx);
                    window.close_dialog_by_id(id, cx);
                }
                _ => return Err("redis-mode"),
            }
            Ok(())
        })
    }
}
