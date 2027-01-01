//! Profile policy and bounded artifact resolution, shared by secure network transports.
use crate::preparation::{ArtifactReader, PreparationError, PreparationOptions};
use rustman_domain::{
    catalog::Workspace,
    tls::{TlsProfile, TlsProfileRef},
};
use rustman_protocol_api::{TlsClientConfig, MAX_TLS_FILE_BYTES, tls_profile_origin, matches_tls_scope};
use std::collections::HashSet;

pub const MAX_TLS_PROFILES: usize = 32;

pub fn validate_profiles(profiles: &[TlsProfile]) -> Result<(), &'static str> {
    if profiles.len() > MAX_TLS_PROFILES {
        return Err("At most 32 TLS profiles are supported");
    }
    let mut ids = HashSet::new();
    let mut names = HashSet::new();
    for profile in profiles {
        rustman_domain::catalog::validate_name(&profile.name)?;
        if !ids.insert(profile.id) || !names.insert(profile.name.trim()) {
            return Err("TLS profile names and identities must be unique");
        }
        if tls_profile_origin(&profile.origin)? != profile.origin {
            return Err("Use a canonical TLS origin such as https://host, mqtts://host, tcps://host:port, tls://IP:port (NATS) or rediss://IP:port (Redis)");
        }
        if profile.ca_file.is_none() && profile.client.is_none() {
            return Err("Choose a CA file or a client certificate and key");
        }
        let mut paths = Vec::new();
        paths.extend(profile.ca_file.iter());
        if let Some(client) = &profile.client {
            paths.extend([&client.certificate_file, &client.private_key_file]);
        }
        for path in paths {
            if path.len() > 4096
                || path.chars().any(char::is_control)
                || !std::path::Path::new(path).is_absolute()
            {
                return Err("Certificate files require absolute paths of at most 4096 bytes");
            }
        }
    }
    Ok(())
}
pub fn preparation_options(
    workspace: &Workspace,
    fallback: &PreparationOptions,
) -> PreparationOptions {
    let mut options = workspace
        .network
        .clone()
        .map(crate::network_settings::preparation_options)
        .unwrap_or_else(|| fallback.clone());
    options.tls_profiles = workspace.tls_profiles.clone();
    options.authentication = fallback.authentication.clone();
    options
}
pub async fn resolve_profile(
    profile: &TlsProfile,
    artifacts: &dyn ArtifactReader,
) -> Result<TlsClientConfig, PreparationError> {
    validate_profiles(std::slice::from_ref(profile))
        .map_err(|e| PreparationError::Tls(e.into()))?;
    if !profile.enabled {
        return Err(PreparationError::Tls(
            "Selected TLS profile is disabled".into(),
        ));
    }
    let ca_pem = match &profile.ca_file {
        Some(path) => Some(read_file(path, artifacts).await?),
        None => None,
    };
    let (client_certificate_pem, client_key_pem) = match &profile.client {
        Some(client) => (
            Some(read_file(&client.certificate_file, artifacts).await?),
            Some(read_file(&client.private_key_file, artifacts).await?.into()),
        ),
        None => (None, None),
    };
    Ok(TlsClientConfig {
        origin: profile.origin.clone(),
        ca_pem,
        client_certificate_pem,
        client_key_pem,
    })
}
async fn read_file(
    path: &str,
    artifacts: &dyn ArtifactReader,
) -> Result<Vec<u8>, PreparationError> {
    let artifact = artifacts
        .read(path, MAX_TLS_FILE_BYTES)
        .await
        .map_err(|_| {
            PreparationError::Tls(
                "Certificate file unavailable or exceeds 256 KiB; select readable PEM files".into(),
            )
        })?;
    if artifact.bytes.is_empty() || artifact.bytes.len() as u64 > MAX_TLS_FILE_BYTES {
        return Err(PreparationError::Tls(
            "Certificate files must contain 1 to 262144 bytes".into(),
        ));
    }
    Ok(artifact.bytes)
}
pub async fn prepare_tls(
    selection: &TlsProfileRef,
    url: &str,
    options: &PreparationOptions,
    artifacts: &dyn ArtifactReader,
) -> Result<TlsClientConfig, PreparationError> {
    let TlsProfileRef::Profile { id } = selection else {
        return Err(PreparationError::Tls(
            "TLS profile unavailable after import; explicitly select a local profile".into(),
        ));
    };
    let profile = options
        .tls_profiles
        .iter()
        .find(|p| p.id == *id)
        .ok_or_else(|| {
            PreparationError::Tls(
                "Selected TLS profile no longer exists; choose another profile".into(),
            )
        })?;
    if !matches_tls_scope(&profile.origin, url) {
        return Err(PreparationError::Tls(
            "Request URL does not match the selected TLS profile origin".into(),
        ));
    }
    resolve_profile(profile, artifacts).await
}
