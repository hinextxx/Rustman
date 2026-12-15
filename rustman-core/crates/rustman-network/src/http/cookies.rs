use reqwest_cookie_store::CookieStoreMutex;
use rustman_protocol_api::cookies::{
    CookieInventory, CookieKey, CookieMetadata, HttpCookieInspection, COOKIE_INSPECTION_LIMIT,
};
use std::sync::Arc;

#[derive(Clone, Default)]
pub struct HttpCookieStore(pub(super) Arc<CookieStoreMutex>);

impl HttpCookieInspection for HttpCookieStore {
    fn inspect(&self) -> Result<CookieInventory, &'static str> {
        let store = self
            .0
            .lock()
            .map_err(|_| "HTTP cookie session is unavailable")?;
        let total = store.iter_unexpired().count();
        let mut entries = store
            .iter_unexpired()
            .take(COOKIE_INSPECTION_LIMIT)
            .map(|cookie| CookieMetadata {
                key: CookieKey {
                    domain: cookie.domain.as_cow().unwrap_or_default().into_owned(),
                    path: cookie.path.to_string(),
                    name: cookie.name().to_string(),
                },
                host_only: matches!(cookie.domain, cookie_store::CookieDomain::HostOnly(_)),
                secure: cookie.secure().unwrap_or(false),
                http_only: cookie.http_only().unwrap_or(false),
                same_site: cookie
                    .same_site()
                    .map(|value| value.to_string())
                    .unwrap_or_else(|| "Unspecified".into()),
                expires: match cookie.expires {
                    cookie_store::CookieExpiration::SessionEnd => "Session end".into(),
                    cookie_store::CookieExpiration::AtUtc(time) => time.to_string(),
                },
            })
            .collect::<Vec<_>>();
        entries.sort_by(|a, b| a.key.cmp(&b.key));
        Ok(CookieInventory { entries, total })
    }

    fn remove(&self, key: &CookieKey) -> Result<bool, &'static str> {
        let mut store = self
            .0
            .lock()
            .map_err(|_| "HTTP cookie session is unavailable")?;
        Ok(store.remove(&key.domain, &key.path, &key.name).is_some())
    }

    fn clear(&self) -> Result<(), &'static str> {
        self.0
            .lock()
            .map_err(|_| "HTTP cookie session is unavailable")?
            .clear();
        Ok(())
    }
}
