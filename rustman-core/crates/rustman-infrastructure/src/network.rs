//! Desktop-owned network configuration without protocol or GUI state.

use std::ffi::OsString;

use rustman_application::preparation::PreparationOptions;

pub const HTTP_PROXY_ENV: &str = "RUSTMAN_HTTP_PROXY";
pub const HTTPS_PROXY_ENV: &str = "RUSTMAN_HTTPS_PROXY";

pub fn preparation_options_from_environment() -> PreparationOptions {
    preparation_options(
        std::env::var_os(HTTP_PROXY_ENV),
        std::env::var_os(HTTPS_PROXY_ENV),
    )
}

fn preparation_options(http: Option<OsString>, https: Option<OsString>) -> PreparationOptions {
    PreparationOptions {
        authentication: Default::default(),
        tls_profiles: Vec::new(),
        http_proxy: nonempty_utf8(http),
        https_proxy: nonempty_utf8(https),
    }
}

fn nonempty_utf8(value: Option<OsString>) -> Option<String> {
    value
        .and_then(|value| value.into_string().ok())
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}
