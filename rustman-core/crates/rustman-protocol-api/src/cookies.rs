//! Session-cookie metadata; cookie values never cross the inspection port.

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct CookieKey {
    pub domain: String,
    pub path: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CookieMetadata {
    pub key: CookieKey,
    pub host_only: bool,
    pub secure: bool,
    pub http_only: bool,
    pub same_site: String,
    pub expires: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CookieInventory {
    pub entries: Vec<CookieMetadata>,
    pub total: usize,
}

pub const COOKIE_INSPECTION_LIMIT: usize = 256;

pub trait HttpCookieInspection: Send + Sync {
    fn inspect(&self) -> Result<CookieInventory, &'static str>;
    fn remove(&self, key: &CookieKey) -> Result<bool, &'static str>;
    fn clear(&self) -> Result<(), &'static str>;
}
