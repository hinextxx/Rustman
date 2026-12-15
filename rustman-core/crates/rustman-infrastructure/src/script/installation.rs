//! Resolve explicit, packaged or same-checkout helpers, never PATH or the host itself.
use std::{
    ffi::OsStr,
    path::{Path, PathBuf},
};

fn binary_name() -> &'static str {
    if cfg!(windows) {
        "rustman-script-worker.exe"
    } else {
        "rustman-script-worker"
    }
}

pub(super) fn resolve(host: &Path, manifest: &Path, explicit: Option<&OsStr>) -> Option<PathBuf> {
    if let Some(path) = explicit.map(PathBuf::from) {
        return (path.is_absolute() && path.is_file()).then_some(path);
    }
    if !host.is_absolute() {
        return None;
    }
    let directory = host.parent()?;
    let name = binary_name();
    let packaged = directory
        .file_name()
        .is_some_and(|n| n == "MacOS" || n == "Resources")
        && directory
            .parent()?
            .file_name()
            .is_some_and(|n| n == "Contents");
    if packaged {
        let worker = directory.parent()?.join("Resources").join(name);
        return worker.is_file().then_some(worker);
    }
    let sibling = directory.join(name);
    if sibling.is_file() {
        return Some(sibling);
    }
    let core = manifest.parent()?.parent()?;
    let repository = core.parent()?;
    // Development fallback is restricted to this checkout's Cargo output directories.
    for target in [repository.join("target"), core.join("target")] {
        for profile in ["debug", "release"] {
            if host.starts_with(target.join(profile)) {
                let worker = core.join("target").join(profile).join(name);
                return worker.is_file().then_some(worker);
            }
        }
    }
    None
}
