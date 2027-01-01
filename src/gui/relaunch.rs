//! Workspace relaunch uses GPUI's public API and only a verified own bundle.
use gpui_kit::{App, Global};
use std::path::{Path, PathBuf};

struct WorkspaceRelaunch(Option<PathBuf>);

pub(crate) fn background_development() -> bool {
    cfg!(all(
        debug_assertions,
        target_os = "macos",
        not(feature = "acceptance")
    )) && std::env::var("RUSTMAN_DEV_NATIVE").as_deref() == Ok("1")
        && std::env::var("RUSTMAN_DEV_BACKGROUND").as_deref() == Ok("1")
}
impl Global for WorkspaceRelaunch {}

/// A development bundle must never silently open the ordinary user's store.
pub(crate) fn validate_development_launch() -> Result<(), String> {
    if std::env::var("RUSTMAN_DEV_NATIVE").as_deref() != Ok("1") {
        return Ok(());
    }
    let failure = || {
        "Development native isolation is invalid; use scripts/rustman/reopen-dev-native.sh"
            .to_string()
    };
    let bundle = std::env::var_os("RUSTMAN_DEV_NATIVE_BUNDLE")
        .map(PathBuf::from)
        .ok_or_else(failure)?;
    let executable = std::env::current_exe()
        .and_then(|path| path.canonicalize())
        .map_err(|_| failure())?;
    if !own_bundle(&bundle, &executable, "RustmanDevelopment") {
        return Err(failure());
    }
    let root = super::installation::development_root().ok_or_else(failure)?;
    let workspace = std::env::var_os("RUSTMAN_GUI_STORAGE_DIR")
        .map(PathBuf::from)
        .ok_or_else(failure)?;
    if !workspace.is_absolute() {
        return Err(failure());
    }
    let workspace = workspace.canonicalize().map_err(|_| failure())?;
    if std::env::var("RUSTMAN_DEV_BACKGROUND").as_deref() == Ok("1")
        && (!background_development()
            || !matches!(
                std::env::var("RUSTMAN_BACKGROUND_CYCLE").as_deref(),
                Ok("1" | "2" | "3" | "4")
            )
            || workspace != bundle.parent().ok_or_else(failure)?.join("workspace"))
    {
        return Err(failure());
    }
    let marker =
        std::fs::symlink_metadata(workspace.join(".rustman-dev-native")).map_err(|_| failure())?;
    let logs = std::env::var_os("RUSTMAN_LOG_DIR")
        .map(PathBuf::from)
        .ok_or_else(failure)?;
    if workspace == root
        || !workspace.starts_with(&root)
        || !marker.file_type().is_file()
        || logs.canonicalize().map_err(|_| failure())?
            != bundle
                .parent()
                .ok_or_else(failure)?
                .join("logs")
                .canonicalize()
                .map_err(|_| failure())?
    {
        return Err(failure());
    }
    Ok(())
}

pub(crate) fn configure(cx: &mut App) -> bool {
    // A normal LaunchServices restart can bring a background exercise to the front.
    if background_development() {
        cx.set_global(WorkspaceRelaunch(None));
        return false;
    }
    let executable = std::env::current_exe()
        .ok()
        .and_then(|path| path.canonicalize().ok());
    let bundle = executable.and_then(|executable| {
        let development = (std::env::var("RUSTMAN_DEV_NATIVE").as_deref() == Ok("1"))
            .then(|| std::env::var_os("RUSTMAN_DEV_NATIVE_BUNDLE"))
            .flatten()
            .map(PathBuf::from)
            .filter(|bundle| own_bundle(bundle, &executable, "RustmanDevelopment"));
        development.or_else(|| {
            cx.app_path().ok().filter(|bundle| {
                executable
                    .strip_prefix(bundle.join("Contents/MacOS"))
                    .is_ok()
                    && bundle.is_absolute()
                    && bundle
                        .extension()
                        .is_some_and(|extension| extension == "app")
            })
        })
    });
    let available = bundle.is_some();
    cx.set_global(WorkspaceRelaunch(bundle));
    available
}

fn own_bundle(bundle: &Path, executable: &Path, name: &str) -> bool {
    bundle.is_absolute()
        && bundle
            .extension()
            .is_some_and(|extension| extension == "app")
        && bundle.join("Contents/Info.plist").is_file()
        && bundle
            .join("Contents/MacOS")
            .join(name)
            .canonicalize()
            .is_ok_and(|path| path == executable)
}

pub(crate) fn available(cx: &App) -> bool {
    cx.try_global::<WorkspaceRelaunch>()
        .is_some_and(|state| state.0.is_some())
}

pub(crate) fn notice(cx: &App) -> &'static str {
    if available(cx) {
        "Current request drafts are retained. Rustman will close active connections and services, then reopen in this directory. Saved services and requests will not start automatically."
    } else {
        "Current request drafts are retained. Rustman will close active connections and services and exit. Open Rustman again to use this directory. Saved services and requests will not start automatically."
    }
}

pub(crate) fn after_shutdown(cx: &mut App) {
    if let Some(bundle) = cx
        .try_global::<WorkspaceRelaunch>()
        .and_then(|state| state.0.clone())
    {
        cx.set_restart_path(bundle);
        cx.restart();
    } else {
        cx.quit();
    }
}
