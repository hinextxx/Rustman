//! Validates persistent network policy without retaining transport clients.
use crate::preparation::PreparationOptions;
use rustman_domain::catalog::WorkspaceNetworkSettings;

pub fn validate_workspace_network_settings(
    settings: &WorkspaceNetworkSettings,
) -> Result<(), &'static str> {
    for value in [&settings.http_proxy, &settings.https_proxy] {
        if value.is_empty() {
            continue;
        }
        let invalid = "Proxy must be an HTTP(S) endpoint without a path, query or fragment";
        if value.len() > 4096 || value.chars().any(char::is_control) || value.trim() != value {
            return Err(invalid);
        }
        let url = url::Url::parse(value).map_err(|_| invalid)?;
        if !matches!(url.scheme(), "http" | "https")
            || url.host_str().is_none()
            || !matches!(url.path(), "" | "/")
            || url.query().is_some()
            || url.fragment().is_some()
        {
            return Err(invalid);
        }
    }
    Ok(())
}

pub fn preparation_options(settings: WorkspaceNetworkSettings) -> PreparationOptions {
    let nonempty = |value: String| if value.is_empty() { None } else { Some(value) };
    PreparationOptions {
        authentication: Default::default(),
        tls_profiles: Vec::new(),
        http_proxy: nonempty(settings.http_proxy),
        https_proxy: nonempty(settings.https_proxy),
    }
}

pub fn graphql_operation_timeout(value: &str) -> Result<u64, &'static str> {
    let value = value
        .trim()
        .parse::<u64>()
        .map_err(|_| "Operation timeout must be 100 to 300000 milliseconds")?;
    validate_graphql_operation_timeout(value)?;
    Ok(value)
}

pub fn validate_graphql_operation_timeout(value: u64) -> Result<(), &'static str> {
    if (100..=300_000).contains(&value) {
        Ok(())
    } else {
        Err("Operation timeout must be 100 to 300000 milliseconds")
    }
}
