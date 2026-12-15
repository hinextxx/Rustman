use super::*;
use rustman_application::domain::{
    tls::{TlsProfile, TlsProfileRef},
    TlsProfileId,
};

pub(super) async fn validate_profile_files(profile: &TlsProfile) -> Result<(), String> {
    let mut profile = profile.clone();
    profile.enabled = true;
    let material = rustman_application::tls::resolve_profile(&profile, &TokioArtifactReader)
        .await
        .map_err(|error| error.to_string())?;
    rustman_network::validate_tls_material(&material).map_err(|error| error.to_string())
}

impl NativeGuiController {
    pub(super) async fn save_tls_profile(&mut self, profile: TlsProfile) -> Result<(), String> {
        rustman_application::tls::validate_profiles(std::slice::from_ref(&profile))
            .map_err(str::to_string)?;
        if profile.enabled {
            validate_profile_files(&profile).await?;
        }
        let mut profiles = self
            .workspace
            .navigation_projection()
            .await
            .map_err(storage)?
            .workspace
            .workspace
            .value
            .tls_profiles;
        if let Some(existing) = profiles.iter_mut().find(|p| p.id == profile.id) {
            *existing = profile;
        } else {
            profiles.push(profile);
        }
        self.workspace
            .set_tls_profiles(profiles)
            .await
            .map_err(storage)?;
        self.toast("TLS profile saved; certificate contents are not stored in the workspace")
            .await;
        Ok(())
    }
    pub(super) async fn delete_tls_profile(&mut self, id: TlsProfileId) -> Result<(), String> {
        let mut profiles = self
            .workspace
            .navigation_projection()
            .await
            .map_err(storage)?
            .workspace
            .workspace
            .value
            .tls_profiles;
        if !profiles.iter().any(|p| p.id == id) {
            return Err("TLS profile no longer exists".into());
        }
        profiles.retain(|p| p.id != id);
        self.workspace
            .set_tls_profiles(profiles)
            .await
            .map_err(storage)?;
        self.toast("TLS profile deleted; requests using it require an explicit replacement")
            .await;
        Ok(())
    }
    pub(super) async fn set_request_tls_profile(
        &mut self,
        request_id: String,
        selection: Option<TlsProfileRef>,
    ) -> Result<(), String> {
        if let Some(selection) = &selection {
            let TlsProfileRef::Profile { id } = selection else {
                return Err("Choose a local TLS profile".into());
            };
            let projection = self.workspace.navigation_projection().await.map_err(storage)?;
            if !projection
                .workspace
                .workspace
                .value
                .tls_profiles
                .iter()
                .any(|p| p.id == *id && p.enabled)
            {
                return Err("TLS profile is missing or disabled".into());
            }
        }
        self.update_definition(&request_id, |definition| {
            match &mut definition.protocol {
                ProtocolDefinition::Http(http) => http.tls_profile = selection,
                ProtocolDefinition::Mqtt(mqtt) => mqtt.tls_profile = selection,
                ProtocolDefinition::Tcp(tcp) => tcp.tls_profile = selection,
                _ => return Err("Use this protocol's Security action to select a TLS profile".into()),
            }
            Ok(())
        })
        .await?;
        self.toast("TLS selection updated; Save the request to persist it")
            .await;
        Ok(())
    }
}
