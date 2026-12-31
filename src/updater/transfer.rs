//! Blocking I/O runs off the UI thread. A failed delta gets a fresh staging area.
use super::{
    feed::{self, Asset, Release},
    layout, package,
};
use anyhow::{ensure, Context, Result};
use reqwest::{
    blocking::{Client, Response},
    redirect::Policy,
};
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    time::Duration,
};

const REPOSITORY: &str = "https://github.com/hinextxx/Rustman/releases";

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
}

fn client() -> Result<Client> {
    Ok(Client::builder()
        .https_only(true)
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(300))
        .redirect(Policy::custom(|attempt| {
            let url = attempt.url();
            if attempt.previous().len() >= 5
                || url.scheme() != "https"
                || url.port_or_known_default() != Some(443)
                || !matches!(
                    url.host_str(),
                    Some(
                        "github.com"
                            | "release-assets.githubusercontent.com"
                            | "objects.githubusercontent.com"
                    )
                )
            {
                return attempt.error("Untrusted release redirect");
            }
            attempt.follow()
        }))
        .user_agent(concat!("Rustman/", env!("CARGO_PKG_VERSION")))
        .build()?)
}

fn response(response: Response) -> Result<Response> {
    ensure!(
        response.status() == reqwest::StatusCode::OK,
        "Release service returned {}",
        response.status()
    );
    Ok(response)
}

pub(super) fn check(target: &str, current: &str) -> Result<Option<Release>> {
    let client = client()?;
    let read = |suffix: &str, limit: u64| -> Result<Vec<u8>> {
        let url = format!("{REPOSITORY}/latest/download/Rustman-{target}.update.json{suffix}");
        let request = client.get(url).timeout(Duration::from_secs(20)).send()?;
        let mut data = Vec::new();
        response(request)?.take(limit + 1).read_to_end(&mut data)?;
        ensure!(data.len() as u64 <= limit, "Invalid feed size");
        Ok(data)
    };
    feed::parse(
        read("", feed::MAX_FEED)?,
        read(".sig", feed::MAX_SIGNATURE)?,
        feed::PUBLIC_KEY,
        target,
        current,
    )
}

pub(super) fn download(
    root: &Path,
    target: &str,
    current: &str,
    release: &Release,
    progress: impl Fn(Progress) -> bool,
) -> Result<Staged> {
    let client = client()?;
    stage(root, target, current, release, progress, |name| {
        let url = format!("{REPOSITORY}/download/v{}/{name}", release.version);
        response(client.get(url).send()?)
    })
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
    let try_asset = |asset: &Asset, delta: bool| -> Result<Staged> {
        ensure!(
            progress(Progress {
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
        save(open(&asset.name)?, &archive, asset, delta, &progress)?;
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
        })
    };
    if let Some(delta) = release.delta.as_ref() {
        if let Ok(verified) = try_asset(delta, true) {
            return Ok(verified);
        }
    }
    try_asset(&release.full, false)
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
