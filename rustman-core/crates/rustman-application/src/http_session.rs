//! Metadata-only HTTP inspection; mutation never touches saved requests.
use rustman_protocol_api::cookies::{CookieInventory, CookieKey, HttpCookieInspection};

#[derive(Debug, Clone)]
pub struct HttpSessionInspection {
    pub cookies: Result<CookieInventory, String>,
    pub context: Result<crate::preparation::HttpRequestContext, String>,
}

#[derive(Debug, Clone, Default)]
pub enum CookieAction {
    #[default]
    Inspect,
    Remove(CookieKey),
    Clear,
}

pub fn inspect_cookies(
    port: &dyn HttpCookieInspection,
    action: CookieAction,
) -> Result<CookieInventory, String> {
    match action {
        CookieAction::Inspect => {}
        CookieAction::Remove(key) => {
            port.remove(&key)?;
        }
        CookieAction::Clear => port.clear()?,
    }
    port.inspect().map_err(str::to_string)
}
