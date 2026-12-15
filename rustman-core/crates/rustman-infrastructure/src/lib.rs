//! Concrete host adapters. Application policy never imports this crate.
pub mod artifact;
pub mod export;
pub mod migration;
pub mod network;
mod records;
pub mod script;
pub mod simulator;
pub mod storage;
pub mod workspace_restore;
pub mod workspace_open;
