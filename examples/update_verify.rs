//! Integration exercise for release-produced files. Never invokes the real installer.
use anyhow::{ensure, Context, Result};
use std::{
    cell::Cell,
    fs,
    io::{self, Cursor, ErrorKind, Read},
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
#[path = "../src/updater/staging.rs"]
mod transfer;

fn app_name(target: &str) -> &'static str {
    if target.starts_with("macos-") {
        "Rustman.app"
    } else {
        "Rustman"
    }
}

// This mode only stages the proposed files beside the unpacked, authenticated
// previous release in the private CI scratch directory. Never run either app.
fn candidate(case: &Path, repo: &Path, target: &str, current: &str, version: &str) -> Result<()> {
    ensure!(case
        .file_name()
        .is_some_and(|n| n.to_string_lossy().starts_with("update-check.")));
    ensure!(matches!(
        target,
        "macos-arm64" | "macos-x86_64" | "linux-x86_64" | "windows-x86_64"
    ));
    let key = fs::read_to_string(case.join("public"))?;
    ensure!(key.trim() != feed::PUBLIC_KEY.trim());
    let filename = format!("Rustman-{target}.update.json");
    let release = feed::parse(
        fs::read(repo.join(filename))?,
        fs::read(case.join("candidate.json.sig"))?,
        &key,
        target,
        current,
    )?
    .context("Expected a new candidate")?;
    ensure!(release.version == version);
    let name = app_name(target);
    let root = case.join(name);
    let full = repo.join(&release.full.name);
    release.full.verify(&full)?;
    let has_delta = release.delta.is_some();
    for damage in [false, true] {
        if damage && !has_delta {
            break;
        }
        let opened = Cell::new(0);
        let staged = transfer::stage(
            &root,
            target,
            current,
            &release,
            |_| true,
            |asset| {
                let position = opened.get();
                opened.set(position + 1);
                let mut bytes = fs::read(repo.join(asset))?;
                if has_delta && position == 0 {
                    ensure!(asset == release.delta.as_ref().unwrap().name);
                    if damage {
                        *bytes.first_mut().context("Empty delta")? ^= 1;
                    }
                } else {
                    ensure!(asset == release.full.name);
                }
                Ok(Cursor::new(bytes))
            },
        )?;
        ensure!(opened.get() == if damage { 2 } else { 1 });
        ensure!(staged.delta == (has_delta && !damage));
        transfer::verify(&root, staged.temp.path(), target, current, &key)?;
        let installed = staged.temp.path().join("new").join(name);
        // Both the reconstructed delta and the fallback must agree with every
        // file, digest and mode in the independently verified complete package.
        package::verify_tree(&full, &installed, version, target, None)?;
    }
    println!("{target}: client readback passed from {current} to {version}, delta and corrupt-delta fallback exercised = {has_delta}");
    Ok(())
}

fn assert_clean(root: &Path) -> Result<()> {
    ensure!(root.is_dir(), "Original installation missing");
    for entry in fs::read_dir(root.parent().unwrap())? {
        let entry = entry?;
        ensure!(
            entry.path() == root || entry.file_name() == "packages",
            "Leaked update files"
        );
    }
    Ok(())
}

fn io_failures(
    root: &Path,
    target: &str,
    current: &str,
    release: &feed::Release,
    repo: &Path,
    limited: bool,
) -> Result<()> {
    let opened = Cell::new(0);
    if limited {
        // The harness sets a real per-process file size limit. A partial write
        // must clean up without trying the larger full download.
        let err = transfer::stage(
            root,
            target,
            current,
            release,
            |_| true,
            |asset| {
                opened.set(opened.get() + 1);
                Ok(fs::File::open(repo.join(asset))?)
            },
        )
        .unwrap_err();
        ensure!(
            err.downcast_ref::<io::Error>()
                .is_some_and(|e| e.kind() == ErrorKind::FileTooLarge),
            "{err:#}"
        );
        ensure!(opened.get() == 1);
        return assert_clean(root);
    }
    for kind in [
        ErrorKind::NetworkUnreachable,
        ErrorKind::StorageFull,
        ErrorKind::PermissionDenied,
    ] {
        opened.set(0);
        let err = transfer::stage(
            root,
            target,
            current,
            release,
            |_| true,
            |_| -> Result<fs::File> {
                opened.set(opened.get() + 1);
                Err(io::Error::from(kind).into())
            },
        )
        .unwrap_err();
        ensure!(err
            .downcast_ref::<io::Error>()
            .is_some_and(|e| e.kind() == kind));
        ensure!(
            opened.get()
                == if kind == ErrorKind::NetworkUnreachable {
                    2
                } else {
                    1
                }
        );
        assert_clean(root)?;
    }
    // A transport failure after some bytes have been written is different
    // from a failure to connect. Exercise both delta and full transfer paths.
    struct Disconnect;
    impl Read for Disconnect {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            Err(ErrorKind::ConnectionReset.into())
        }
    }
    let partial = Cell::new(0);
    let err = transfer::stage(
        root,
        target,
        current,
        release,
        |p| {
            if p.downloaded > 0 && p.downloaded < p.total {
                partial.set(partial.get() + 1);
            }
            true
        },
        |asset| {
            Ok(fs::File::open(repo.join(asset))?
                .take(128)
                .chain(Disconnect))
        },
    )
    .unwrap_err();
    ensure!(err
        .downcast_ref::<io::Error>()
        .is_some_and(|e| e.kind() == ErrorKind::ConnectionReset));
    ensure!(partial.get() == 2);
    assert_clean(root)?;
    opened.set(0);
    ensure!(transfer::stage(
        root,
        target,
        current,
        release,
        |p| p.downloaded == 0,
        |asset| {
            opened.set(opened.get() + 1);
            Ok(fs::File::open(repo.join(asset))?)
        }
    )
    .is_err());
    ensure!(opened.get() == 1);
    assert_clean(root)
}

fn exercise(case: &Path, target: &str, key: &str, limited: bool) -> Result<()> {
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
    let name = app_name(target);
    let root = case.join("old").join(name);
    let original = fs::read(root.join(layout::desktop(target)))?;
    io_failures(&root, target, current, &release, &repo, limited)?;
    ensure!(fs::read(root.join(layout::desktop(target)))? == original);
    if limited {
        println!("{target}: partial file write, cleanup and no full retry passed");
        return Ok(());
    }
    let mut bad_sig = sig.clone();
    bad_sig[0] = if bad_sig[0] == b'A' { b'B' } else { b'A' };
    ensure!(feed::parse(bytes.clone(), bad_sig, key, target, current).is_err());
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
    let expected = case.join("next").join(name);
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
    drop(fallback);
    assert_clean(&root)?;
    println!("{target}: signed delta, bad signature, offline, interrupted transfer, storage failure, cancellation, tamper and fallback passed");
    Ok(())
}

fn main() -> Result<()> {
    if std::env::args_os().nth(1).as_deref() == Some("--candidate".as_ref()) {
        let args: Vec<_> = std::env::args().skip(2).collect();
        ensure!(args.len() == 5);
        return candidate(
            &PathBuf::from(&args[0]).canonicalize()?,
            Path::new(&args[1]),
            &args[2],
            &args[3],
            &args[4],
        );
    }
    let limited = std::env::args_os().nth(2).as_deref() == Some("--limited".as_ref());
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
        exercise(&base.join(target), target, &key, limited)?;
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
