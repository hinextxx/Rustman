// Adapted from the MIT-licensed rs-snap7 snap7-server crate.
// See THIRD_PARTY_NOTICES.md for source and license information.

#[allow(dead_code, clippy::all, clippy::pedantic)]
pub mod dispatch;
#[allow(dead_code, clippy::all, clippy::pedantic)]
pub mod error;
#[allow(dead_code, clippy::all, clippy::pedantic)]
pub mod handshake;
#[allow(dead_code, clippy::all, clippy::pedantic)]
pub mod server;
#[allow(dead_code, clippy::all, clippy::pedantic)]
pub mod store;

pub use server::{S7Server, ServerConfig};
pub use store::{area, CpuState, DataStore};
