//! Process-level installation exercise. Local runs use only copies of this
//! example. Hosted packaging jobs can also launch their verified desktop.
use anyhow::{bail, ensure, Context, Result};
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
    thread,
    time::{Duration, Instant},
};
use tempfile::TempDir;
use uuid::Uuid;

#[path = "update_install/hosted.rs"]
mod hosted;
#[path = "../src/updater/install.rs"]
mod install;
#[path = "update_install/workspace.rs"]
mod workspace;

const APP: &str = if cfg!(target_os = "macos") {
    "Rustman.app"
} else {
    "Rustman"
};
const MARKER: &str = if cfg!(target_os = "macos") {
    "Contents/Resources/rustman-install.json"
} else {
    "rustman-install.json"
};
const FIXTURE: &str = "RUSTMAN_INSTALL_EXERCISE";
const COOKIE: &str = "RUSTMAN_INSTALL_COOKIE";

struct Staged {
    root: PathBuf,
    temp: TempDir,
}

fn executable(app: &Path) -> PathBuf {
    hosted::executable(app)
}

fn acceptance() -> Result<PathBuf> {
    Ok(
        PathBuf::from(env::var_os("RUSTMAN_ACCEPTANCE_ROOT").context("Missing acceptance root")?)
            .canonicalize()?,
    )
}

fn fixture() -> Result<PathBuf> {
    let path = PathBuf::from(env::var_os(FIXTURE).context("Missing fixture")?).canonicalize()?;
    ensure!(
        path.parent() == Some(acceptance()?.as_path())
            && path
                .file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with("installation-exercise-"))
    );
    let token = env::var(COOKIE)?;
    Uuid::parse_str(&token)?;
    ensure!(fs::read_to_string(path.join("cookie"))? == token);
    Ok(path)
}

fn installed_root() -> Option<PathBuf> {
    let app = fixture().ok()?.join(APP);
    (env::current_exe().ok()?.canonicalize().ok()? == executable(&app)).then_some(app)
}

// Signature and bundle verification are exercised separately by update_verify.
// This fixture uses a unique, private marker and a closed test-only file list.
fn verify_tree(root: &Path, version: &str) -> Result<()> {
    let base = fixture()?;
    ensure!(root.canonicalize()? == root && root.starts_with(base));
    ensure!(root.file_name().unwrap() == APP && !executable(root).is_symlink());
    ensure!(fs::read_to_string(root.join(MARKER))? == format!("{}-{version}", env::var(COOKIE)?));
    for entry in walkdir::WalkDir::new(root) {
        let e = entry?;
        ensure!(
            !e.path().is_symlink()
                && (e.file_type().is_dir()
                    || e.path() == executable(root)
                    || e.path() == root.join(MARKER))
        );
    }
    Ok(())
}

fn validate_installed(root: &Path) -> Result<()> {
    verify_tree(root, "old")
}

fn verify_staged(root: &Path, temp: &Path) -> Result<()> {
    let sandbox = fixture()?;
    ensure!(root == sandbox.join(APP));
    let candidate = temp.join("new").join(APP);
    if sandbox.join("candidate.sha256").is_file() {
        return hosted::verify(&sandbox, &candidate);
    }
    verify_tree(&candidate, "new")
}

fn make_app(path: &Path, marker: &str) -> Result<()> {
    let exe = executable(path);
    fs::create_dir_all(exe.parent().unwrap())?;
    fs::copy(env::current_exe()?, &exe)?;
    fs::create_dir_all(path.join(MARKER).parent().unwrap())?;
    fs::write(path.join(MARKER), marker)?;
    Ok(())
}

fn run_child() -> Result<()> {
    let sandbox = fixture()?;
    let app = sandbox.join(APP);
    ensure!(env::current_exe()?.canonicalize()?.starts_with(&sandbox));
    if install::startup()? {
        return Ok(());
    }
    ensure!(installed_root().as_deref() == Some(app.as_path()));
    match env::args().nth(1).as_deref() {
        Some("install") => {
            ensure!(!install::awaiting_confirmation() && install::confirm_launch());
            let stage = tempfile::Builder::new()
                .prefix(".rustman-update-")
                .tempdir_in(&sandbox)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(stage.path(), fs::Permissions::from_mode(0o700))?;
            }
            let new = stage.path().join("new").join(APP);
            if sandbox.join("candidate.sha256").is_file() {
                hosted::verify(&sandbox, &sandbox.join("candidate").join(APP))?;
                fs::rename(sandbox.join("candidate"), stage.path().join("new"))?;
            } else {
                make_app(&new, &format!("{}-new", env::var(COOKIE)?))?;
            }
            if sandbox.join("tamper").is_file() {
                fs::write(new.join("unmanaged"), "extra")?;
            }
            fs::write(
                sandbox.join("stage"),
                stage
                    .path()
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .as_bytes(),
            )?;
            let result = install::install_and_relaunch(Staged {
                root: app,
                temp: stage,
            });
            if sandbox.join("tamper").is_file() || sandbox.join("locked").is_file() {
                ensure!(result.is_err());
            } else {
                result?;
            }
        }
        Some("--rustman-update-first-launch") => {
            ensure!(install::awaiting_confirmation());
            verify_tree(&app, "new")?;
            // Application rollback must leave previously acknowledged data and
            // new user-owned files outside the installation intact.
            ensure!(fs::read(sandbox.join("workspace"))? == b"independent");
            fs::write(sandbox.join("saved-before-confirmation"), b"draft\0\xFF")?;
            if sandbox.join("crash").is_file() {
                bail!("Intentional first-launch failure");
            }
            ensure!(install::confirm_launch() && !install::awaiting_confirmation());
            fs::write(sandbox.join("launched"), "new")?;
            #[cfg(windows)]
            thread::sleep(Duration::from_secs(2));
        }
        None => {
            validate_installed(&app)?;
            if sandbox.join("crash").is_file() {
                ensure!(fs::read(sandbox.join("saved-before-confirmation"))? == b"draft\0\xFF");
            }
            fs::write(sandbox.join("launched"), "old")?;
        }
        _ => bail!("Unexpected fixture command"),
    }
    Ok(())
}

fn exercise(parent: &Path, case: &str) -> Result<()> {
    let sandbox = tempfile::Builder::new()
        .prefix("installation-exercise-")
        .tempdir_in(parent)?;
    let dir = sandbox.path();
    let app = dir.join(APP);
    let id = Uuid::new_v4().to_string();
    let saved = if case == "crash" {
        env::var_os("RUSTMAN_INSTALL_EXERCISE_STORAGE")
            .map(|worker| {
                let worker = PathBuf::from(worker);
                workspace::Workspace::create(&worker, &worker, dir).map(|store| (worker, store))
            })
            .transpose()?
    } else {
        None
    };
    fs::write(dir.join("cookie"), &id)?;
    fs::write(dir.join("workspace"), "independent")?;
    fs::write(dir.join(case), case)?;
    make_app(&app, &format!("{id}-old"))?;
    let gate = fs::File::open(app.join(MARKER))?;
    gate.try_lock_shared()?;
    let conflict = if case == "locked" {
        // A shared gate admits startup but prevents the second updater from
        // obtaining its exclusive transaction lock during handoff.
        let lock = fs::File::create_new(dir.join(".rustman-update.lock"))?;
        lock.try_lock_shared()?;
        Some(lock)
    } else {
        None
    };
    let result = Command::new(executable(&app))
        .arg("install")
        .env(FIXTURE, dir)
        .env(COOKIE, &id)
        .env_remove("RUSTMAN_GUI_STORAGE_DIR")
        .env_remove("RUSTMAN_LOG_DIR")
        .current_dir(dir)
        .status()?;
    ensure!(result.success(), "Exercise process failed");
    // A second instance with a shared lock prevents replacement until it exits.
    thread::sleep(Duration::from_millis(350));
    ensure!(fs::read_to_string(app.join(MARKER))? == format!("{id}-old"));
    let stage = dir.join(fs::read_to_string(dir.join("stage"))?);
    if case == "late-tamper" {
        // Handoff has completed, but the other instance still holds the marker.
        // A second verification in the helper must catch this late mutation.
        ensure!(stage.canonicalize()?.parent() == Some(dir));
        ensure!(stage.join("ready").is_file());
        fs::write(stage.join("new").join(APP).join("unmanaged"), b"late")?;
    }
    drop(gate);
    drop(conflict);
    let expected = if case == "success" { "new" } else { "old" };
    let start = Instant::now();
    let rejected = matches!(case, "tamper" | "locked");
    while !rejected
        && !(fs::read_to_string(dir.join("launched")).is_ok_and(|v| v == expected)
            && (case != "success" || !stage.exists()))
    {
        ensure!(
            start.elapsed() < Duration::from_secs(45),
            "Timed out in {case}"
        );
        thread::sleep(Duration::from_millis(100));
    }
    ensure!(fs::read_to_string(app.join(MARKER))? == format!("{id}-{expected}"));
    ensure!(fs::read(dir.join("workspace"))? == b"independent");
    if rejected {
        ensure!(!stage.exists() && !dir.join("launched").exists());
    }
    if matches!(case, "crash" | "success") {
        ensure!(fs::read(dir.join("saved-before-confirmation"))? == b"draft\0\xFF");
    } else {
        ensure!(!dir.join("saved-before-confirmation").exists());
    }
    if case == "late-tamper" {
        ensure!(fs::read(stage.join("new").join(APP).join("unmanaged"))? == b"late");
        ensure!(!stage.join("old").exists());
    }
    if let Some((worker, store)) = saved {
        store.verify(&worker, dir)?;
        println!("Saved request and unsaved draft survived rollback");
    }
    println!("Installation exercise {case} passed");
    Ok(())
}

fn main() -> Result<()> {
    if env::var_os(FIXTURE).is_some() {
        return run_child();
    }
    let parent = PathBuf::from(
        env::args_os()
            .nth(1)
            .context("Pass the acceptance directory")?,
    )
    .canonicalize()?;
    ensure!(parent == acceptance()?);
    if env::args().nth(2).as_deref() == Some("--hosted") {
        return hosted::exercise(&parent);
    }
    for case in ["success", "crash", "tamper", "late-tamper", "locked"] {
        exercise(&parent, case)?;
    }
    Ok(())
}
