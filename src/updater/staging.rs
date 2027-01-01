//! Offline staging shared by the desktop client and the release readback tool.
use super::{
    feed::{self, Asset, Release},
    layout, package,
};
use anyhow::{ensure, Context, Result};
use std::{
    cell::Cell,
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug)]
pub struct Progress {
    pub downloaded: u64,
    pub total: u64,
    pub delta: bool,
}

#[derive(Debug)]
pub struct Staged {
    pub(super) root: PathBuf,
    pub(super) temp: tempfile::TempDir,
    pub(crate) delta: bool,
}

fn save(
    mut input: impl Read,
    path: &Path,
    asset: &Asset,
    delta: bool,
    progress: &impl Fn(Progress) -> bool,
) -> Result<()> {
    let mut out = File::create_new(path)?;
    let mut buf = [0u8; 64 * 1024];
    let mut state = Progress {
        delta,
        downloaded: 0,
        total: asset.size,
    };
    ensure!(progress(state), "Update cancelled");
    loop {
        let n = input.read(&mut buf)?;
        if n == 0 {
            break;
        }
        state.downloaded += n as u64;
        ensure!(state.downloaded <= state.total, "Oversized download");
        out.write_all(&buf[..n])?;
        ensure!(progress(state), "Update cancelled");
    }
    out.sync_all()?;
    drop(out);
    asset.verify(path)
}

pub(super) fn stage<R: Read>(
    root: &Path,
    target: &str,
    current: &str,
    release: &Release,
    progress: impl Fn(Progress) -> bool,
    open: impl Fn(&str) -> Result<R>,
) -> Result<Staged> {
    layout::validate(root, target, current)?;
    let parent = root.parent().context("No installation parent")?;
    let name = root.file_name().context("Missing application name")?;
    let cancelled = Cell::new(false);
    let report = |state| {
        let keep_going = progress(state);
        cancelled.set(!keep_going);
        keep_going
    };
    let try_asset = |asset: &Asset, delta: bool| -> Result<Staged> {
        ensure!(
            report(Progress {
                downloaded: 0,
                total: asset.size,
                delta
            }),
            "Update cancelled"
        );
        let temp = tempfile::Builder::new()
            .prefix(".rustman-update-")
            .tempdir_in(parent)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(temp.path(), fs::Permissions::from_mode(0o700))?;
        }
        let path = temp.path();
        fs::write(path.join("feed.json"), &release.bytes)?;
        fs::write(path.join("feed.sig"), &release.signature)?;
        let archive = path.join("payload.tar.gz");
        save(open(&asset.name)?, &archive, asset, delta, &report)?;
        fs::create_dir(path.join("new"))?;
        let output = path.join("new").join(name);
        package::reconstruct(
            &archive,
            root,
            &output,
            &release.version,
            target,
            delta.then_some(current),
        )?;
        Ok(Staged {
            root: root.to_owned(),
            temp,
            delta,
        })
    };
    if let Some(delta) = release.delta.as_ref() {
        match try_asset(delta, true) {
            Ok(verified) => return Ok(verified),
            // Fetching a larger archive cannot repair a storage failure. Keep the
            // original cause for the UI and never start another request after cancel.
            Err(error) if cancelled.get() || storage_failure(&error) => return Err(error),
            Err(_) => {}
        }
    }
    try_asset(&release.full, false)
}

fn storage_failure(error: &anyhow::Error) -> bool {
    use io::ErrorKind;
    error.chain().any(|cause| {
        cause.downcast_ref::<io::Error>().is_some_and(|e| {
            matches!(
                e.kind(),
                ErrorKind::StorageFull
                    | ErrorKind::QuotaExceeded
                    | ErrorKind::FileTooLarge
                    | ErrorKind::ReadOnlyFilesystem
                    | ErrorKind::PermissionDenied
                    | ErrorKind::WriteZero
            )
        })
    })
}

/// Authenticate the staged tree again after the old processes have released it.
pub(super) fn verify(
    root: &Path,
    temp: &Path,
    target: &str,
    current: &str,
    key: &str,
) -> Result<()> {
    let release = feed::parse(
        layout::read_small(&temp.join("feed.json"), feed::MAX_FEED)?,
        layout::read_small(&temp.join("feed.sig"), feed::MAX_SIGNATURE)?,
        key,
        target,
        current,
    )?
    .context("Stale update")?;
    let archive = temp.join("payload.tar.gz");
    let from = if release.full.verify(&archive).is_ok() {
        None
    } else {
        release
            .delta
            .context("No matching delta")?
            .verify(&archive)?;
        Some(current)
    };
    let new = temp.join("new");
    ensure!(
        fs::symlink_metadata(&new)?.is_dir() && fs::read_dir(&new)?.count() == 1,
        "Invalid staging layout"
    );
    let output = new.join(root.file_name().context("Missing install name")?);
    package::verify_tree(&archive, &output, &release.version, target, from)?;
    #[cfg(target_os = "macos")]
    if layout::platform() == Some(target) {
        layout::verify_bundle(&output, &release.version)?;
    }
    Ok(())
}
