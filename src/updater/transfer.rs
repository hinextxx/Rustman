//! Blocking HTTPS is kept out of the offline staging and verification path.
pub(super) use super::staging::verify;
pub(crate) use super::staging::{Progress, Staged};
use super::{
    feed::{self, Release},
    staging::stage,
};
use anyhow::{ensure, Result};
use reqwest::{
    blocking::{Client, Response},
    redirect::Policy,
};
use std::{io::Read, path::Path, time::Duration};

const REPOSITORY: &str = "https://github.com/hinextxx/Rustman/releases";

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
