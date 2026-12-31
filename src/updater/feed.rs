//! Signed release metadata. Neither the update host nor a download URL comes from the feed.
use anyhow::{ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use ed25519_dalek::{Signature, VerifyingKey};
use semver::Version;
use serde::Deserialize;
use std::path::Path;

use super::package;

pub(super) const MAX_FEED: u64 = 65_536;
pub(super) const MAX_SIGNATURE: u64 = 128;
pub(super) const PUBLIC_KEY: &str = include_str!("../../scripts/rustman/update-public-key.txt");
pub(super) const APP: &str = "io.rustman.desktop";

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Asset {
    pub name: String,
    pub size: u64,
    pub sha256: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Delta {
    from: String,
    name: String,
    size: u64,
    sha256: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    schema: u32,
    app: String,
    platform: String,
    version: String,
    notes: String,
    full: Asset,
    delta: Option<Delta>,
}

#[derive(Debug, Clone)]
pub struct Release {
    pub version: String,
    pub notes: String,
    pub size: u64,
    pub delta_size: Option<u64>,
    pub(super) full: Asset,
    pub(super) delta: Option<Asset>,
    pub(super) bytes: Vec<u8>,
    pub(super) signature: Vec<u8>,
}

fn stable(value: &str) -> Result<Version> {
    let version = Version::parse(value)?;
    ensure!(
        version.pre.is_empty() && version.build.is_empty(),
        "Expected a stable release"
    );
    Ok(version)
}

pub(super) fn valid_hash(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

impl Asset {
    pub(super) fn verify(&self, path: &Path) -> Result<()> {
        package::check_file(path, self.size, &self.sha256)
    }

    fn validate(&self, expected: String) -> Result<()> {
        ensure!(
            self.name == expected
                && (1..=512 * 1024 * 1024).contains(&self.size)
                && valid_hash(&self.sha256),
            "Invalid update asset"
        );
        Ok(())
    }
}

pub(super) fn parse(
    bytes: Vec<u8>,
    signature: Vec<u8>,
    key: &str,
    platform: &str,
    current: &str,
) -> Result<Option<Release>> {
    ensure!(
        bytes.len() <= MAX_FEED as usize && signature.len() <= MAX_SIGNATURE as usize,
        "Oversized update metadata"
    );
    let raw = STANDARD.decode(key.trim())?;
    let public = VerifyingKey::from_bytes(raw.as_slice().try_into()?)?;
    let signed = Signature::from_slice(&STANDARD.decode(std::str::from_utf8(&signature)?.trim())?)?;
    public
        .verify_strict(&bytes, &signed)
        .context("Invalid update signature")?;
    let m: Manifest = serde_json::from_slice(&bytes)?;
    ensure!(
        m.schema == 1 && m.app == APP && m.platform == platform && m.notes.len() <= 32768,
        "Unexpected update target"
    );
    let version = stable(&m.version)?;
    if version <= stable(current)? {
        return Ok(None);
    }
    let stem = format!("Rustman-{version}-{platform}");
    m.full.validate(format!("{stem}.full.tar.gz"))?;
    let delta = if let Some(d) = m.delta {
        let from = stable(&d.from)?;
        ensure!(from < version, "Invalid update base");
        let asset = Asset {
            name: d.name,
            size: d.size,
            sha256: d.sha256,
        };
        asset.validate(format!("{stem}.from-{from}.delta.tar.gz"))?;
        (d.from == current && asset.size < m.full.size).then_some(asset)
    } else {
        None
    };
    Ok(Some(Release {
        version: m.version,
        notes: m.notes,
        size: m.full.size,
        delta_size: delta.as_ref().map(|a| a.size),
        full: m.full,
        delta,
        bytes,
        signature,
    }))
}
