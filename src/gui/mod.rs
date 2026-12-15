//! Rustman native desktop module graph.

mod actions;
mod window_diagnostics;
mod environment;
pub mod external_import;
pub mod response_captures;
pub mod catalog_notes;
pub(crate) mod export;
mod industrial;
mod i18n;
pub(crate) mod installation;
pub mod intent;
mod legacy;
pub(crate) mod native_controller;
mod native_migration;
mod native_session;
pub mod workspace_backup;
pub mod workspaces;
mod protocol;
mod proto_files;
mod realtime;
mod retention;
pub(crate) mod relaunch;
pub(crate) mod traffic;
pub(crate) mod security;
pub mod run;
pub mod session;
pub mod snapshot;
pub mod storage;
pub mod theme;
pub mod update;
pub mod views;

pub mod assets {
    pub use gpui_kit::assets::Assets;

}

pub const APP_DISPLAY_NAME: &str = "Rustman";
pub(crate) mod runner;
