//! Redis stores only profile and credential references in request snapshots.
use super::*;
use rustman_application::{
    domain::{request::RedisCredentialRef, tls::TlsProfileRef, CredentialId, TlsProfileId},
    protocol::{redis::RedisAuthentication, redis_tls_origin},
};
mod dialog;
pub(super) use dialog::SecurityForm;

fn selected_profile(selection: &RedisSecuritySelection) -> Option<TlsProfileId> {
    match selection.tls_profile {
        TlsProfileRef::Profile { id } => Some(id),
        TlsProfileRef::Unavailable => None,
    }
}

fn usable(profile: &TlsProfile) -> bool {
    profile.enabled
        && profile.ca_file.is_some()
        && redis_tls_origin(&profile.origin).is_ok_and(|origin| origin == profile.origin)
}

impl RedisWorkspace {
    fn selected_tls(&self) -> Option<&TlsProfile> {
        let id = selected_profile(self.security.as_ref()?)?;
        self.tls_profiles.iter().find(|profile| profile.id == id)
    }

    pub(super) fn options(&self) -> PreparationOptions {
        PreparationOptions {
            tls_profiles: self.selected_tls().cloned().into_iter().collect(),
            ..Default::default()
        }
    }

    pub(in crate::gui::views::app_view) fn set_context(
        &mut self,
        context: crate::gui::environment::TemplateContext,
        profiles: &[TlsProfile],
        cx: &mut Context<Self>,
    ) {
        // A live operation cannot silently move to a different resolved database,
        // authority or certificate selection when the environment changes.
        let active = self.cancellation.is_some() || self.pubsub.busy() || self.write.busy();
        let endpoint = self.url.read(cx).value();
        let changed = active
            && (self.context.resolve(&endpoint).ok() != context.resolve(&endpoint).ok()
                || self
                    .selected_tls()
                    .is_some_and(|old| !profiles.contains(old)));
        self.context = context;
        if self.tls_profiles != profiles {
            self.tls_profiles = profiles.to_owned();
        }
        if changed {
            self.disconnect(cx);
            self.status = tr("Redis scope changed. Reconnect to continue.").into();
        }
    }

    fn credential(&self) -> Option<&RedisCredentialRef> {
        self.security.as_ref()?.authentication.as_ref()
    }

    pub(super) fn credential_available(&self) -> bool {
        self.credential()
            .is_some_and(|reference| self.service.credentials.available(reference))
    }

    pub(super) fn security_summary(&self, cx: &App) -> &'static str {
        let endpoint = self
            .context
            .resolve(&self.url.read(cx).value())
            .unwrap_or_default();
        let Some(selection) = &self.security else {
            return if endpoint.starts_with("rediss://") {
                tr("Choose a TLS profile in Security")
            } else {
                tr("Plaintext · Trusted networks only")
            };
        };
        let Some(profile) = self.selected_tls().filter(|profile| usable(profile)) else {
            return tr("Choose a TLS profile in Security");
        };
        if !redis_tls_origin(&endpoint).is_ok_and(|origin| origin == profile.origin)
            || selection
                .authentication
                .as_ref()
                .is_some_and(|reference| reference.origin != profile.origin)
        {
            return tr("Redis TLS origin mismatch");
        }
        if selection.authentication.is_none() {
            tr("TLS without ACL")
        } else if self.credential_available() {
            tr("TLS with session ACL")
        } else {
            tr("Enter Redis session credentials in Security")
        }
    }

    pub(super) fn forget_credential(&mut self, cx: &mut Context<Self>) {
        if let Some(reference) = self.credential() {
            let result = self.service.credentials.clear(reference.id);
            self.disconnect(cx);
            self.credential_generation = uuid::Uuid::new_v4();
            self.status = result
                .map(|_| tr("Redis session credentials cleared").to_owned())
                .unwrap_or_else(|error| error);
            cx.notify();
        }
    }

    pub(in crate::gui::views::app_view) fn clear_session_credentials(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        self.credential_generation = uuid::Uuid::new_v4();
        if let Some(form) = self.security_form.take() {
            let _ = form.update(cx, |form, cx| form.revoke(cx));
        }
        let result = self.service.credentials.clear_all();
        if self.credential().is_some() {
            self.disconnect(cx);
            self.status = tr("Redis session credentials cleared").into();
        }
        cx.notify();
        result
    }

    fn apply_security(&mut self, form: &SecurityForm, cx: &App) -> Result<(), String> {
        let previous = self.credential().cloned();
        let endpoint = self
            .context
            .resolve(&self.url.read(cx).value())
            .map_err(|_| tr("Check the Redis endpoint"))?;
        rustman_application::protocol::redis::validate_endpoint(&endpoint, 2000)
            .map_err(|_| tr("Check the Redis endpoint"))?;
        let mode = form.mode(cx).ok_or(tr("Choose a Redis security mode"))?;
        let selection = if mode == 0 {
            if !endpoint.starts_with("redis://") {
                return Err(tr("Plaintext requires redis://IP:port/db").into());
            }
            None
        } else {
            let origin =
                redis_tls_origin(&endpoint).map_err(|_| tr("TLS requires rediss://IP:port/db"))?;
            let profile = form
                .profile(cx)
                .ok_or(tr("Choose a Redis TLS profile with a CA"))?;
            if !usable(profile) || profile.origin != origin || !self.tls_profiles.contains(profile)
            {
                return Err(tr("Redis TLS origin mismatch").into());
            }
            let tls_profile = TlsProfileRef::Profile { id: profile.id };
            let authentication = if mode == 2 {
                let reference = previous
                    .as_ref()
                    .filter(|old| {
                        old.id != CredentialId::UNAVAILABLE
                            && old.origin == origin
                            && self.selected_tls() == Some(profile)
                    })
                    .cloned()
                    .unwrap_or_else(|| RedisCredentialRef {
                        id: CredentialId::new(),
                        origin,
                    });
                let credentials = &self.service.credentials;
                if let Some(value) = form.authentication(cx) {
                    credentials
                        .set(reference.clone(), value)
                        .map_err(|error| tr(&error).to_owned())?;
                } else if !credentials.available(&reference) {
                    return Err(tr("Enter the Redis ACL username and password").into());
                }
                Some(reference)
            } else {
                None
            };
            Some(RedisSecuritySelection {
                tls_profile,
                authentication,
            })
        };
        if let Some(old) = previous {
            if selection
                .as_ref()
                .and_then(|security| security.authentication.as_ref())
                != Some(&old)
            {
                self.service.credentials.clear(old.id)?;
            }
        }
        self.security = selection;
        self.credential_generation = uuid::Uuid::new_v4();
        self.status = tr("Redis security updated. Save keeps references only.").into();
        Ok(())
    }
}
