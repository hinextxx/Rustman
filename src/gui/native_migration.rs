//! Pure-Rust migration from pre-native desktop documents.

#[path = "native_bridge/inventory.rs"]
pub(crate) mod inventory;
#[path = "native_bridge/payloads.rs"]
pub(crate) mod payloads;
#[path = "native_bridge/preflight.rs"]
pub(crate) mod preflight;
#[path = "native_bridge/resolution.rs"]
pub(crate) mod resolution;
