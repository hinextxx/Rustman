//! The desktop and its five helpers form one installation unit.
use anyhow::{bail, ensure, Context, Result};
use serde::Deserialize;
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
};
use walkdir::WalkDir;

pub(super) const MAX_METADATA: u64 = 16 * 1024 * 1024;
pub(super) const MAX_FILES: usize = 20_000;

pub(super) fn platform() -> Option<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => Some("macos-arm64"),
        ("macos", "x86_64") => Some("macos-x86_64"),
        ("windows", "x86_64") => Some("windows-x86_64"),
        ("linux", "x86_64") => Some("linux-x86_64"),
        _ => None,
    }
}

pub(super) fn desktop(platform: &str) -> &'static str {
    match platform {
        "macos-arm64" | "macos-x86_64" => "Contents/MacOS/Rustman",
        "windows-x86_64" => "rustman.exe",
        _ => "rustman",
    }
}

fn resources(platform: &str) -> &'static str {
    if platform.starts_with("macos-") {
        "Contents/Resources/"
    } else {
        ""
    }
}

fn marker(platform: &str) -> String {
    format!("{}rustman-install.json", resources(platform))
}

pub(super) fn development_build() -> bool {
    cfg!(any(debug_assertions, feature = "acceptance"))
        || std::env::var_os("RUSTMAN_DEV_NATIVE").is_some()
}

pub(super) fn installed_root() -> Option<PathBuf> {
    if development_build() {
        return None;
    }
    let target = platform()?;
    let exe = std::env::current_exe().ok()?.canonicalize().ok()?;
    let mac = target.starts_with("macos-");
    let root = exe.ancestors().nth(if mac { 3 } else { 1 })?;
    let name = if mac { "Rustman.app" } else { "Rustman" };
    (root.file_name()? == name
        && exe == root.join(desktop(target))
        && fs::symlink_metadata(root.join(marker(target))).is_ok_and(|m| m.is_file()))
    .then(|| root.to_owned())
}

pub(super) fn executable(root: &Path) -> PathBuf {
    root.join(desktop(platform().unwrap_or_default()))
}

pub(super) fn validate_installed(root: &Path) -> Result<()> {
    validate(
        root,
        platform().context("Unsupported update platform")?,
        env!("CARGO_PKG_VERSION"),
    )?;
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Marker {
    schema: u32,
    version: String,
    platform: String,
    files: Vec<String>,
}

pub(super) fn safe_path(path: &str) -> Result<()> {
    ensure!(
        !path.is_empty()
            && path.len() <= 2048
            && !path.contains(['\\', ':', '\0'])
            && !path.chars().any(char::is_control),
        "Invalid package path"
    );
    for name in path.split('/') {
        ensure!(
            !name.is_empty() && !name.ends_with(['.', ' ']) && name.len() <= 255,
            "Unsafe path component"
        );
        let stem = name
            .split('.')
            .next()
            .unwrap_or_default()
            .to_ascii_uppercase();
        ensure!(
            !matches!(
                stem.as_str(),
                "AUX" | "CON" | "NUL" | "PRN" | "CONIN$" | "CONOUT$"
            ) && !(stem.len() == 4
                && (stem.starts_with("LPT") || stem.starts_with("COM"))
                && stem.as_bytes()[3].is_ascii_digit()),
            "Reserved device name"
        );
    }
    Ok(())
}

pub(super) fn read_small(path: &Path, limit: u64) -> Result<Vec<u8>> {
    use std::io::Read;
    let meta = fs::symlink_metadata(path)?;
    ensure!(
        meta.is_file() && meta.len() <= limit,
        "Invalid metadata file"
    );
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(limit + 1)
        .read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= limit, "Oversized metadata");
    Ok(bytes)
}

#[cfg(windows)]
fn reject_reparse_point(path: &Path) -> Result<()> {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    ensure!(
        fs::symlink_metadata(path)?.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0,
        "Reparse point in application directory"
    );
    Ok(())
}

pub(super) fn validate(root: &Path, target: &str, version: &str) -> Result<HashSet<String>> {
    #[cfg(windows)]
    reject_reparse_point(root)?;
    ensure!(
        fs::symlink_metadata(root)?.is_dir(),
        "Invalid application root"
    );
    let marker_path = marker(target);
    let declared: Marker =
        serde_json::from_slice(&read_small(&root.join(&marker_path), MAX_METADATA)?)?;
    ensure!(
        declared.schema == 1
            && declared.platform == target
            && declared.version == version
            && declared.files.len() <= MAX_FILES,
        "Wrong installed version or platform"
    );
    let mac = target.starts_with("macos-");
    let mut paths = HashSet::new();
    let mut dirs = HashSet::new();
    for name in declared.files {
        safe_path(&name)?;
        ensure!(paths.insert(name), "Duplicate application path");
    }
    ensure!(paths.contains(&marker_path), "Incomplete package inventory");
    if mac {
        paths.insert("Contents/_CodeSignature/CodeResources".to_owned());
        ensure!(
            paths.contains("Contents/Info.plist"),
            "Missing application metadata"
        );
    }
    let mut executables = vec![desktop(target).to_owned()];
    for name in [
        "rustman-storaged",
        "rustman-iotd",
        "rustman-sim",
        "rustman-runner",
        "rustman-script-worker",
    ] {
        let extension = if target.starts_with("windows-") {
            ".exe"
        } else {
            ""
        };
        executables.push(format!("{}{name}{extension}", resources(target)));
    }
    for name in executables {
        ensure!(paths.contains(&name), "Missing Rustman executable");
        #[cfg(unix)]
        if !target.starts_with("windows-") {
            use std::os::unix::fs::PermissionsExt;
            ensure!(
                fs::symlink_metadata(root.join(&name))?.permissions().mode() & 0o111 != 0,
                "Application file is not executable"
            );
        }
    }
    for path in &paths {
        for dir in Path::new(path).ancestors().skip(1) {
            dirs.insert(dir.to_owned());
        }
    }
    let mut seen = HashSet::new();
    for entry in WalkDir::new(root)
        .follow_root_links(false)
        .min_depth(1)
        .max_depth(64)
    {
        let entry = entry?;
        #[cfg(windows)]
        reject_reparse_point(entry.path())?;
        let rel = entry.path().strip_prefix(root)?;
        if entry.file_type().is_dir() {
            ensure!(
                entry.depth() < 64 && dirs.contains(rel),
                "Unmanaged folder in application directory"
            );
        } else if entry.file_type().is_file() {
            let name = rel
                .to_str()
                .context("Non-Unicode application path")?
                .replace(std::path::MAIN_SEPARATOR, "/");
            ensure!(
                paths.contains(&name) && seen.insert(name),
                "Unmanaged file in application directory"
            );
        } else {
            bail!("Links or special files in application directory");
        }
    }
    ensure!(seen == paths, "Incomplete application directory");
    Ok(paths)
}

#[cfg(target_os = "macos")]
pub(super) fn verify_bundle(bundle: &Path, version: &str) -> Result<()> {
    use std::process::Command;
    ensure!(
        Command::new("/usr/bin/codesign")
            .args(["--verify", "--deep", "--strict"])
            .arg(bundle)
            .status()?
            .success(),
        "Invalid macOS bundle signature"
    );
    let plist = bundle.join("Contents/Info.plist");
    for (field, expected) in [
        ("CFBundleIdentifier", super::feed::APP),
        ("CFBundleShortVersionString", version),
        ("CFBundleExecutable", "Rustman"),
    ] {
        let value = Command::new("/usr/bin/plutil")
            .args(["-extract", field, "raw", "-o", "-"])
            .arg(&plist)
            .output()?;
        ensure!(
            value.status.success() && std::str::from_utf8(&value.stdout)?.trim() == expected,
            "Unexpected macOS bundle field {field}"
        );
    }
    Ok(())
}
