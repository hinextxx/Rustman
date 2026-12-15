//! Native Rustman desktop installation paths.

#[cfg(not(feature = "acceptance"))]
use std::ffi::OsString;
use std::path::PathBuf;

use directories::ProjectDirs;

const RUSTMAN_QUALIFIER: &str = "io";
const RUSTMAN_ORGANIZATION: &str = "rustman";
const RUSTMAN_APPLICATION: &str = "Rustman";

pub(crate) fn helper_candidates(executable: &std::path::Path, name: &str) -> Vec<PathBuf> {
    let Some(directory) = executable.parent() else {
        return Vec::new();
    };
    let mut candidates = vec![directory.join(name)];
    if let Some(parent) = directory.parent() {
        match directory.file_name().and_then(|name| name.to_str()) {
            Some("MacOS") => candidates.push(parent.join("Resources").join(name)),
            // Cargo tests/examples live below the active profile, including external targets.
            Some("deps" | "examples") => candidates.push(parent.join(name)),
            _ => {}
        }
    }
    candidates
}
#[cfg(not(feature = "acceptance"))]
const RUSTMAN_GUI_STORAGE_DIR: &str = "RUSTMAN_GUI_STORAGE_DIR";

pub(crate) fn rustman_storage_dir() -> Result<PathBuf, String> {
    #[cfg(feature = "acceptance")]
    {
        let executable = std::env::current_exe().map_err(|error| error.to_string())?;
        acceptance_storage_dir(&executable, normal_storage_dir().as_deref())
    }
    #[cfg(not(feature = "acceptance"))]
    normal_storage_path(std::env::var_os(RUSTMAN_GUI_STORAGE_DIR))
        .ok_or_else(|| "Rustman storage directory is unavailable".into())
}

pub(crate) fn gui_log_path() -> Result<PathBuf, String> {
    #[cfg(feature = "acceptance")]
    let path = rustman_storage_dir()?.join("logs").join("rustman-gui.log");
    #[cfg(not(feature = "acceptance"))]
    let path = normal_gui_log_path(std::env::var_os("RUSTMAN_LOG_DIR"), std::env::temp_dir())?;
    if let Some(directory) = path.parent() {
        std::fs::create_dir_all(directory)
            .map_err(|error| format!("Cannot create GUI log directory: {error}"))?;
    }
    Ok(path)
}

#[cfg(not(feature = "acceptance"))]
fn normal_gui_log_path(value: Option<OsString>, fallback: PathBuf) -> Result<PathBuf, String> {
    let directory = match value {
        Some(value) => {
            let path = PathBuf::from(value);
            if !path.is_absolute() {
                return Err("RUSTMAN_LOG_DIR must be a nonempty absolute directory".into());
            }
            path
        }
        None => fallback,
    };
    Ok(directory.join("rustman-gui.log"))
}

pub(crate) fn workspace_candidate_root() -> Result<Option<PathBuf>, String> {
    #[cfg(feature = "acceptance")]
    {
        let directory = rustman_storage_dir()?;
        let root = directory
            .parent()
            .ok_or("Acceptance workspace has no isolated parent")?;
        Ok(Some(root.to_path_buf()))
    }
    #[cfg(not(feature = "acceptance"))]
    Ok(development_root())
}

pub(crate) fn development_root() -> Option<PathBuf> {
    if std::env::var("RUSTMAN_DEV_NATIVE").as_deref() != Ok("1") {
        return None;
    }
    let bundle = PathBuf::from(std::env::var_os("RUSTMAN_DEV_NATIVE_BUNDLE")?);
    bundle.parent()?.parent()?.canonicalize().ok()
}

fn normal_storage_dir() -> Option<PathBuf> {
    ProjectDirs::from(RUSTMAN_QUALIFIER, RUSTMAN_ORGANIZATION, RUSTMAN_APPLICATION)
        .map(|dirs| dirs.config_dir().to_path_buf())
}

#[cfg(not(feature = "acceptance"))]
fn normal_storage_path(value: Option<OsString>) -> Option<PathBuf> {
    if let Some(path) = storage_override_path(value) {
        return Some(path);
    }
    normal_storage_dir()
}

#[cfg(not(feature = "acceptance"))]
fn storage_override_path(value: Option<OsString>) -> Option<PathBuf> {
    value
        .map(PathBuf::from)
        .filter(|path| !path.as_os_str().is_empty())
}

#[cfg(feature = "acceptance")]
fn acceptance_storage_dir(
    executable: &std::path::Path,
    normal: Option<&std::path::Path>,
) -> Result<PathBuf, String> {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Configuration {
        identity: uuid::Uuid,
        storage_directory: PathBuf,
    }
    let failure = || {
        "Acceptance storage isolation is missing or invalid; refusing to open a database"
            .to_string()
    };
    let resources = executable
        .parent()
        .and_then(std::path::Path::parent)
        .ok_or_else(failure)?
        .join("Resources");
    let manifest = resources.join("acceptance.json");
    if std::fs::metadata(&manifest).map_err(|_| failure())?.len() > 16384 {
        return Err(failure());
    }
    let config: Configuration =
        serde_json::from_slice(&std::fs::read(manifest).map_err(|_| failure())?)
            .map_err(|_| failure())?;
    if !config.storage_directory.is_absolute() || config.identity.is_nil() {
        return Err(failure());
    }
    let directory = config
        .storage_directory
        .canonicalize()
        .map_err(|_| failure())?;
    if normal.is_some_and(|normal| {
        directory.starts_with(
            normal
                .canonicalize()
                .unwrap_or_else(|_| normal.to_path_buf()),
        )
    }) {
        return Err(failure());
    }
    let marker =
        std::fs::read_to_string(directory.join(".rustman-acceptance")).map_err(|_| failure())?;
    if marker.trim() != config.identity.to_string() {
        return Err(failure());
    }
    Ok(directory)
}
