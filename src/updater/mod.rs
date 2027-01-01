//! Stable-channel software updates for the signed, multi-process desktop distribution.
mod feed;
mod install;
mod layout;
mod package;
mod staging;
mod transfer;

use anyhow::{ensure, Context, Result};
use std::path::Path;

pub(crate) use feed::Release;
pub(crate) use install::{awaiting_confirmation, confirm_launch, install_and_relaunch};
use layout::{executable, installed_root, platform, validate_installed};
pub(crate) use transfer::{Progress, Staged};

const CURRENT: &str = env!("CARGO_PKG_VERSION");

#[derive(Clone, Copy)]
pub(crate) enum Failure {
    Network,
    Storage,
    Access,
    Signature,
    Check,
    Download,
}

impl Failure {
    pub(crate) fn classify(error: &anyhow::Error, fallback: Self) -> Self {
        use std::io::{Error, ErrorKind::*};
        for cause in error.chain() {
            if cause.is::<ed25519_dalek::SignatureError>() {
                return Self::Signature;
            }
            if let Some(client) = cause.downcast_ref::<reqwest::Error>() {
                if client.is_timeout() || client.is_connect() || client.is_body() {
                    return Self::Network;
                }
            }
            if let Some(io) = cause.downcast_ref::<Error>() {
                match io.kind() {
                    StorageFull | QuotaExceeded | FileTooLarge | WriteZero => return Self::Storage,
                    PermissionDenied | ReadOnlyFilesystem => return Self::Access,
                    TimedOut | ConnectionRefused | ConnectionReset | ConnectionAborted
                    | NetworkUnreachable | HostUnreachable => return Self::Network,
                    _ => {}
                }
            }
        }
        fallback
    }
}

pub(crate) fn startup() -> Result<bool> {
    if layout::development_build() {
        return Ok(false);
    }
    install::startup()
}

pub(crate) fn enabled() -> bool {
    installed_root().is_some() && !feed::PUBLIC_KEY.trim().is_empty()
}

pub(crate) fn check() -> Result<Option<Release>> {
    ensure!(enabled(), "In-app updates require a packaged installation");
    transfer::check(platform().context("Unsupported platform")?, CURRENT)
}

pub(crate) fn download(
    release: &Release,
    progress: impl Fn(Progress) -> bool + Send + Sync,
) -> Result<Staged> {
    let root = installed_root().context("No updatable installation")?;
    let staged = transfer::download(
        &root,
        platform().context("Unsupported platform")?,
        CURRENT,
        release,
        progress,
    )?;
    verify_staged(&root, staged.temp.path())?;
    Ok(staged)
}

fn verify_staged(root: &Path, temp: &Path) -> Result<()> {
    transfer::verify(
        root,
        temp,
        platform().context("Unsupported platform")?,
        CURRENT,
        feed::PUBLIC_KEY,
    )
}
