//! Bounded, file-by-file reconstruction into a new directory. Never extract paths from tar.
use super::{feed, layout};
use anyhow::{ensure, Context, Result};
use flate2::read::GzDecoder;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs::{self, File},
    io::{self, Read, Write},
    path::Path,
};
use tar::Archive;

const MAX_FILE: u64 = 256 * 1024 * 1024;
const MAX_TREE: u64 = 1024 * 1024 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Index {
    schema: u32,
    platform: String,
    version: String,
    from: Option<String>,
    files: Vec<Item>,
}

#[derive(Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Kind {
    Full,
    Copy,
    Patch,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Item {
    path: String,
    size: u64,
    sha256: String,
    mode: u32,
    kind: Kind,
    base_sha256: Option<String>,
}

pub(super) fn check_file(path: &Path, size: u64, expected: &str) -> Result<()> {
    let meta = fs::symlink_metadata(path)?;
    ensure!(
        meta.is_file() && meta.len() == size,
        "Unexpected update file size or type"
    );
    let mut hash = Sha256::new();
    let count = io::copy(&mut File::open(path)?.take(size + 1), &mut hash)?;
    ensure!(
        count == size && format!("{:x}", hash.finalize()) == expected,
        "Update file hash mismatch"
    );
    Ok(())
}

fn index(
    archive: &mut Archive<impl Read>,
    version: &str,
    platform: &str,
    from: Option<&str>,
) -> Result<Index> {
    let mut first = archive
        .entries()?
        .next()
        .context("Missing update index")??;
    ensure!(
        first.header().entry_type() == tar::EntryType::Regular
            && first.path_bytes().as_ref() == b"update.json"
            && first.size() <= layout::MAX_METADATA,
        "Invalid package index"
    );
    let data: Index = serde_json::from_reader(&mut first)?;
    ensure!(
        data.schema == 1
            && data.platform == platform
            && data.version == version
            && data.from.as_deref() == from
            && !data.files.is_empty()
            && data.files.len() <= layout::MAX_FILES,
        "Unexpected update package"
    );
    let mut names = HashSet::new();
    let mut total = 0u64;
    for file in &data.files {
        layout::safe_path(&file.path)?;
        ensure!(
            names.insert(file.path.to_lowercase())
                && file.size <= MAX_FILE
                && matches!(file.mode, 0o644 | 0o755)
                && feed::valid_hash(&file.sha256),
            "Invalid file metadata"
        );
        total += file.size;
        ensure!(total <= MAX_TREE, "Update too large");
        match file.kind {
            Kind::Full => ensure!(file.base_sha256.is_none(), "Full entry requires a base"),
            Kind::Copy | Kind::Patch => ensure!(
                from.is_some() && file.base_sha256.as_deref().is_some_and(feed::valid_hash),
                "Invalid delta base"
            ),
        }
    }
    Ok(data)
}

impl Item {
    fn base(&self, root: &Path) -> Result<Vec<u8>> {
        let path = root.join(&self.path);
        let data = layout::read_small(&path, MAX_FILE)?;
        ensure!(
            self.base_sha256.as_ref() == Some(&format!("{:x}", Sha256::digest(&data))),
            "Installed file changed"
        );
        Ok(data)
    }

    fn verify(&self, root: &Path) -> Result<()> {
        let path = root.join(&self.path);
        check_file(&path, self.size, &self.sha256)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            ensure!(
                fs::metadata(path)?.permissions().mode() & 0o7777 == self.mode,
                "Wrong file permissions"
            );
        }
        Ok(())
    }
}

fn archive(package: &Path) -> Result<Archive<impl Read>> {
    Ok(Archive::new(
        GzDecoder::new(File::open(package)?).take(MAX_TREE + 64 * 1024 * 1024),
    ))
}

pub(super) fn reconstruct(
    package: &Path,
    base: &Path,
    output: &Path,
    version: &str,
    platform: &str,
    from: Option<&str>,
) -> Result<()> {
    let index = index(&mut archive(package)?, version, platform, from)?;
    fs::create_dir(output)?;
    let mut input = archive(package)?;
    let mut entries = input.entries()?;
    entries.next().context("Missing index")??;
    for item in &index.files {
        let dest = output.join(&item.path);
        fs::create_dir_all(dest.parent().context("Missing parent")?)?;
        let mut file = File::create_new(&dest)?;
        if item.kind == Kind::Copy {
            file.write_all(&item.base(base)?)?;
        } else {
            let mut entry = entries.next().context("Missing package file")??;
            ensure!(
                entry.header().entry_type() == tar::EntryType::Regular
                    && entry.size() <= MAX_FILE
                    && entry.path_bytes().as_ref() == format!("payload/{}", item.path).as_bytes(),
                "Unexpected package entry"
            );
            if item.kind == Kind::Patch {
                let mut rebuilt = Vec::with_capacity(item.size as usize);
                bsdiff::patch(&item.base(base)?, &mut entry, &mut rebuilt)?;
                ensure!(rebuilt.len() as u64 == item.size, "Unexpected patch result");
                file.write_all(&rebuilt)?;
            } else {
                ensure!(
                    entry.size() == item.size && io::copy(&mut entry, &mut file)? == item.size,
                    "Incomplete file"
                );
            }
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            file.set_permissions(fs::Permissions::from_mode(item.mode))?;
        }
        drop(file);
        item.verify(output)?;
    }
    ensure!(
        entries.next().is_none(),
        "Unexpected trailing update entries"
    );
    verify_inventory(output, &index)?;
    Ok(())
}

fn verify_inventory(output: &Path, index: &Index) -> Result<()> {
    let names = layout::validate(output, &index.platform, &index.version)?;
    ensure!(
        names.len() == index.files.len() && index.files.iter().all(|f| names.contains(&f.path)),
        "Package inventory differs from the signed update"
    );
    Ok(())
}

/// Re-open the authenticated package to detect tampering between download and restart.
pub(super) fn verify_tree(
    package: &Path,
    output: &Path,
    version: &str,
    platform: &str,
    from: Option<&str>,
) -> Result<()> {
    let index = index(&mut archive(package)?, version, platform, from)?;
    verify_inventory(output, &index)?;
    for item in &index.files {
        item.verify(output)?;
    }
    Ok(())
}
