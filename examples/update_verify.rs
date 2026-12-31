//! Integration exercise for release-produced files. Never invokes the real installer.
use anyhow::{ensure, Result};
use std::{
    cell::Cell,
    fs,
    io::Cursor,
    path::{Path, PathBuf},
};

// Exercise the desktop's real consumer with a local source and throwaway trust root.
#[allow(dead_code)]
#[path = "../src/updater/feed.rs"]
mod feed;
#[allow(dead_code)]
#[path = "../src/updater/layout.rs"]
mod layout;
#[path = "../src/updater/package.rs"]
mod package;
#[allow(dead_code)]
#[path = "../src/updater/transfer.rs"]
mod transfer;

fn exercise(case: &Path, target: &str, key: &str) -> Result<()> {
    let repo = case.join("releases");
    let filename = format!("Rustman-{target}.update.json");
    let bytes = fs::read(repo.join(&filename))?;
    let sig = fs::read(repo.join(format!("{filename}.sig")))?;
    let parse = |raw: Vec<u8>, platform: &str, version: &str| {
        feed::parse(raw, sig.clone(), key, platform, version)
    };
    let current = "0.1.2";
    let release = parse(bytes.clone(), target, current)?.expect("update");
    ensure!(release.delta_size.is_some_and(|size| size < release.size));
    let mut tampered = bytes.clone();
    tampered.push(b' ');
    ensure!(parse(tampered, target, current).is_err());
    ensure!(parse(bytes.clone(), "wrong-platform", current).is_err());
    ensure!(parse(bytes.clone(), target, "0.1.3")?.is_none());
    ensure!(parse(bytes.clone(), target, "0.2.0")?.is_none());
    ensure!(parse(bytes, target, "0.1.1")?
        .expect("update")
        .delta
        .is_none());
    let name = if target.starts_with("macos-") {
        "Rustman.app"
    } else {
        "Rustman"
    };
    let root = case.join("old").join(name);
    let expected = case.join("next").join(name);
    let original = fs::read(root.join(layout::desktop(target)))?;
    let reader = |asset: &str| Ok(Cursor::new(fs::read(repo.join(asset))?));
    let saw_delta = Cell::new(false);
    let saw_full = Cell::new(false);
    let progress = |p: transfer::Progress| {
        if p.delta {
            saw_delta.set(true)
        } else {
            saw_full.set(true)
        }
        p.downloaded <= p.total
    };
    let stage = transfer::stage(&root, target, current, &release, progress, reader)?;
    ensure!(saw_delta.get() && !saw_full.get());
    let check = |s: &transfer::Staged| -> Result<()> {
        ensure!(s.root == root);
        transfer::verify(&root, s.temp.path(), target, current, key)?;
        let result = s.temp.path().join("new").join(name);
        for item in layout::validate(&expected, target, &release.version)? {
            ensure!(fs::read(expected.join(&item))? == fs::read(result.join(&item))?);
        }
        Ok(())
    };
    check(&stage)?;
    fs::write(
        stage
            .temp
            .path()
            .join("new")
            .join(name)
            .join(layout::desktop(target)),
        b"altered",
    )?;
    ensure!(transfer::verify(&root, stage.temp.path(), target, current, key).is_err());
    drop(stage);
    let extra = root.join("personal.txt");
    fs::write(&extra, b"must survive")?;
    ensure!(transfer::stage(&root, target, current, &release, progress, reader).is_err());
    ensure!(fs::read(&extra)? == b"must survive");
    fs::remove_file(extra)?;
    let runs = Cell::new(0);
    let retry = transfer::stage(&root, target, current, &release, progress, |asset| {
        runs.set(runs.get() + 1);
        let mut data = fs::read(repo.join(asset))?;
        if asset.contains(".delta.") {
            data[0] ^= 1;
        }
        Ok(Cursor::new(data))
    })?;
    ensure!(runs.get() == 2 && saw_full.get());
    check(&retry)?;
    drop(retry);
    ensure!(
        transfer::stage(&root, target, current, &release, progress, |_| Ok(
            Cursor::new(b"bad")
        ))
        .is_err()
    );
    ensure!(transfer::stage(
        &root,
        target,
        current,
        &release,
        |_| false,
        |_| -> Result<fs::File> { panic!("cancelled transfer started") }
    )
    .is_err());
    ensure!(fs::read(root.join(layout::desktop(target)))? == original);
    fs::write(root.join(layout::desktop(target)), b"changed base")?;
    saw_full.set(false);
    let fallback = transfer::stage(&root, target, current, &release, progress, reader)?;
    ensure!(saw_full.get());
    check(&fallback)?;
    ensure!(fs::read(root.join(layout::desktop(target)))? == b"changed base");
    println!("{target}: signed delta, stale/wrong feed, changed base, cancellation, tamper and fallback passed");
    Ok(())
}

fn main() -> Result<()> {
    let base = PathBuf::from(std::env::args_os().nth(1).expect("fixture root")).canonicalize()?;
    let acceptance =
        PathBuf::from(std::env::var_os("RUSTMAN_ACCEPTANCE_ROOT").expect("acceptance root"))
            .canonicalize()?;
    ensure!(
        base.parent() == Some(acceptance.as_path())
            && base
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("signed-updates.")
    );
    let key = fs::read_to_string(base.join("public"))?;
    ensure!(key.trim() != feed::PUBLIC_KEY.trim());
    for target in [
        "macos-arm64",
        "macos-x86_64",
        "linux-x86_64",
        "windows-x86_64",
    ] {
        exercise(&base.join(target), target, &key)?;
    }
    for bad in [
        "../bad",
        "dir/../bad",
        "/absolute",
        "drive:C",
        "bad\\path",
        "./path",
        "file/",
        "a//b",
        "CON.txt",
    ] {
        ensure!(layout::safe_path(bad).is_err());
    }
    Ok(())
}
