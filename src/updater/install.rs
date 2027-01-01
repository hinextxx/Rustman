//! A private copy of the running desktop performs the swap after shutdown.
//! It accepts no destination, executable or patch path on the command line.
use super::{executable, installed_root, validate_installed, verify_staged, Staged};
use anyhow::{bail, ensure, Context, Result};
use sha2::{Digest, Sha256};
use std::{
    env,
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::OnceLock,
    thread,
    time::{Duration, Instant},
};
use uuid::Uuid;

const APPLY: &str = "--rustman-apply-update";
const FIRST: &str = "--rustman-update-first-launch";
const PREFIX: &str = ".rustman-update-";
const LOCK: &str = ".rustman-update.lock";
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
const HELPER: &str = if cfg!(windows) {
    "rustman-update-helper.exe"
} else {
    "rustman-update-helper"
};
const POLL: Duration = Duration::from_millis(100);
const READY: Duration = Duration::from_secs(30);
const LAUNCH: Duration = Duration::from_secs(120);

// Every running packaged desktop holds the original marker open. Locking an existing
// file works even when the application is on a read-only volume.
static RUNNING: OnceLock<File> = OnceLock::new();
static LAUNCH_INFO: OnceLock<(PathBuf, Uuid)> = OnceLock::new();
static CONFIRMED: OnceLock<()> = OnceLock::new();

pub(crate) fn awaiting_confirmation() -> bool {
    LAUNCH_INFO.get().is_some() && CONFIRMED.get().is_none()
}

pub(crate) fn startup() -> Result<bool> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    if args.first().is_some_and(|arg| arg == APPLY) {
        ensure!(args.len() == 1, "Unexpected installer arguments");
        helper()?;
        return Ok(true);
    }
    let first = args.first().is_some_and(|arg| arg == FIRST);
    let Some(root) = installed_root() else {
        ensure!(!first, "Invalid application location");
        return Ok(false);
    };
    let parent = root.parent().context("Missing application parent")?;
    // Hold the gate until the marker has been locked. The first launch is the
    // only child allowed through the gate during the transaction.
    let _gate = if first {
        ensure!(args.len() == 2, "Invalid first launch");
        let temp = parent.join(&args[1]);
        check_stage(&temp, &root)?;
        let answer = claim(&temp, "pending")?;
        LAUNCH_INFO
            .set((temp, answer))
            .map_err(|_| anyhow::anyhow!("Already launched"))?;
        None
    } else {
        match File::open(parent.join(LOCK)) {
            Ok(gate) => {
                gate.try_lock_shared().context("Rustman is being updated")?;
                Some(gate)
            }
            // An old, inaccessible sibling lock must not prevent a second user
            // from starting a read-only installation. The marker is still held.
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::PermissionDenied
                ) =>
            {
                None
            }
            Err(error) => return Err(error.into()),
        }
    };
    let running = File::open(root.join(MARKER))?;
    running
        .try_lock_shared()
        .context("Rustman is being updated")?;
    RUNNING
        .set(running)
        .map_err(|_| anyhow::anyhow!("Already started"))?;
    Ok(false)
}

/// Called after the workspace opened successfully and a real window rendered.
pub(crate) fn confirm_launch() -> bool {
    let Some((dir, answer)) = LAUNCH_INFO.get() else {
        return true;
    };
    if !awaiting_confirmation() {
        return true;
    }
    if answer_challenge(dir, "confirmed", *answer).is_err() {
        return false;
    }
    let _ = CONFIRMED.set(());
    #[cfg(windows)]
    {
        // Windows cannot unlink the helper until it has exited.
        let _ = thread::Builder::new().spawn(move || {
            for _ in 0..300 {
                thread::sleep(POLL);
                if !dir.join("confirmed").exists() && fs::remove_file(dir.join(HELPER)).is_ok() {
                    let _ = fs::remove_dir(dir);
                    break;
                }
            }
        });
    }
    true
}

fn check_stage(temp: &Path, root: &Path) -> Result<()> {
    ensure!(
        root.file_name().is_some_and(|n| n == APP)
            && root.parent() == temp.parent()
            && temp.canonicalize()? == temp
            && root.canonicalize()? == root,
        "Unexpected installation path"
    );
    let suffix = temp
        .file_name()
        .and_then(|s| s.to_str())
        .and_then(|n| n.strip_prefix(PREFIX))
        .context("Unexpected staging directory")?;
    ensure!(
        suffix.len() >= 6 && suffix.bytes().all(|c| c.is_ascii_alphanumeric()),
        "Invalid staging directory name"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        ensure!(
            fs::metadata(temp)?.permissions().mode() & 0o077 == 0,
            "Staging area is not private"
        );
    }
    Ok(())
}

fn digest(path: &Path) -> Result<impl PartialEq> {
    let mut hash = Sha256::new();
    io::copy(&mut File::open(path)?, &mut hash)?;
    Ok(hash.finalize())
}

// A private one-shot challenge pairs the child with its launcher. There is no
// environment variable or command line option that selects an arbitrary file.
fn claim(temp: &Path, name: &str) -> Result<Uuid> {
    let token = temp.join(name);
    let mut challenge = [0; 16];
    let mut answer = [0; 16];
    ensure!(
        fs::symlink_metadata(&token)?.is_file(),
        "No launch challenge"
    );
    let mut input = io::stdin().lock();
    input.read_exact(&mut challenge)?;
    input.read_exact(&mut answer)?;
    ensure!(fs::read(&token)? == challenge, "Invalid launch challenge");
    fs::remove_file(token)?;
    Ok(Uuid::from_bytes(answer))
}

fn answer_challenge(temp: &Path, name: &str, answer: Uuid) -> Result<()> {
    File::create_new(temp.join(name))?.write_all(answer.as_bytes())?;
    Ok(())
}

pub(super) fn start(mut cmd: Command, temp: &Path, challenge: &str) -> Result<(Child, Uuid)> {
    let nonce = Uuid::new_v4();
    let answer = Uuid::new_v4();
    File::create_new(temp.join(challenge))?.write_all(nonce.as_bytes())?;
    let mut child = cmd.stdin(Stdio::piped()).stdout(Stdio::null()).spawn()?;
    let mut pipe = child.stdin.take().context("Missing child pipe")?;
    if let Err(error) = pipe
        .write_all(nonce.as_bytes())
        .and_then(|_| pipe.write_all(answer.as_bytes()))
    {
        stop_child(&mut child)?;
        return Err(error.into());
    }
    Ok((child, answer))
}

pub(super) fn stop_child(child: &mut Child) -> Result<()> {
    if child.try_wait()?.is_none() {
        child.kill()?;
    }
    child.wait()?;
    Ok(())
}

pub(super) fn acknowledged(
    child: &mut Child,
    path: &Path,
    answer: Uuid,
    timeout: Duration,
) -> Result<bool> {
    let start = Instant::now();
    loop {
        if fs::symlink_metadata(path).is_ok_and(|m| m.is_file() && m.len() == 16)
            && fs::read(path)?.as_slice() == answer.as_bytes()
        {
            return Ok(true);
        }
        if child.try_wait()?.is_some() || start.elapsed() >= timeout {
            return Ok(false);
        }
        thread::sleep(POLL);
    }
}

pub(crate) fn install_and_relaunch(staged: Staged) -> Result<()> {
    let Staged { root, temp, .. } = staged;
    ensure!(
        installed_root().as_ref() == Some(&root) && RUNNING.get().is_some(),
        "Not a running installation"
    );
    let dir = temp.path();
    check_stage(dir, &root)?;
    validate_installed(&root)?;
    verify_staged(&root, dir)?;
    for key in ["RUSTMAN_GUI_STORAGE_DIR", "RUSTMAN_LOG_DIR"] {
        if let Some(value) = env::var_os(key) {
            let path = Path::new(&value);
            ensure!(
                path.is_absolute() && !path.canonicalize()?.starts_with(&root),
                "Unsafe application data path"
            );
        }
    }
    let path = dir.join(HELPER);
    let mut file = File::create_new(&path)?;
    io::copy(&mut File::open(executable(&root))?, &mut file)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(fs::Permissions::from_mode(0o700))?;
    }
    file.sync_all()?;
    drop(file);
    let mut cmd = Command::new(path);
    cmd.arg(APPLY)
        .current_dir(root.parent().context("Missing installation parent")?);
    let (mut child, answer) = start(cmd, dir, "handoff")?;
    if !acknowledged(&mut child, &dir.join("ready"), answer, READY).unwrap_or(false) {
        stop_child(&mut child)?;
        bail!("Could not start the installation helper");
    }
    // No RAII deletion after this point. Even a crash must leave the backup.
    let _ = temp.keep();
    Ok(())
}

fn helper() -> Result<()> {
    let exe = env::current_exe()?.canonicalize()?;
    let dir = exe.parent().context("Missing helper directory")?;
    let parent = dir.parent().context("Missing application parent")?;
    let root = parent.join(APP);
    check_stage(dir, &root)?;
    ensure!(exe == dir.join(HELPER), "Unexpected installer name");
    let answer = claim(dir, "handoff")?;
    validate_installed(&root)?;
    ensure!(
        digest(&exe)? == digest(&executable(&root))?,
        "Stale application helper"
    );
    let lock = parent.join(LOCK);
    let gate = match File::create_new(&lock) {
        Ok(file) => {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                file.set_permissions(fs::Permissions::from_mode(0o644))?;
            }
            file
        }
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            ensure!(
                fs::symlink_metadata(&lock)?.is_file(),
                "Invalid update lock"
            );
            File::open(lock)?
        }
        Err(error) => return Err(error.into()),
    };
    gate.try_lock().context("Another update is in progress")?;
    let marker = File::open(root.join(MARKER))?;
    ensure!(
        matches!(marker.try_lock(), Err(fs::TryLockError::WouldBlock)),
        "No active parent"
    );
    answer_challenge(dir, "ready", answer)?;
    let start = Instant::now();
    loop {
        match marker.try_lock() {
            Ok(()) => break,
            Err(fs::TryLockError::WouldBlock) if start.elapsed() < READY => thread::sleep(POLL),
            Err(error) => return Err(error.into()),
        }
    }
    // Windows prevents reading the marker through a second handle while it's
    // exclusively locked. The transaction gate now protects both versions.
    drop(marker);
    let result = replace(&root, dir);
    if result.is_err() {
        drop(gate);
        if validate_installed(&root).is_ok() && digest(&exe)? == digest(&executable(&root))? {
            launch(&root).spawn()?;
        }
    }
    result
}

fn launch(root: &Path) -> Command {
    let mut command = Command::new(executable(root));
    command
        .current_dir(root.parent().unwrap_or(root))
        .stdin(Stdio::null());
    command
}

fn move_tree(from: &Path, to: &Path) -> Result<()> {
    let start = Instant::now();
    loop {
        ensure!(!to.try_exists()?, "Destination already exists");
        match fs::rename(from, to) {
            Ok(()) => return Ok(()),
            Err(_) if cfg!(windows) && start.elapsed() < Duration::from_secs(10) => {
                thread::sleep(POLL)
            }
            Err(error) => return Err(error.into()),
        }
    }
}

fn replace(root: &Path, dir: &Path) -> Result<()> {
    validate_installed(root)?;
    verify_staged(root, dir)?;
    let old = dir.join("old");
    fs::create_dir(&old)?;
    let backup = old.join(APP);
    let new = dir.join("new").join(APP);
    move_tree(root, &backup)?;
    if let Err(error) = move_tree(&new, root) {
        move_tree(&backup, root)?;
        return Err(error);
    }
    let mut cmd = launch(root);
    cmd.arg(FIRST)
        .arg(dir.file_name().context("Missing staging directory")?);
    let mut child = start(cmd, dir, "pending").ok();
    let confirmed = if let Some((process, answer)) = child.as_mut() {
        acknowledged(process, &dir.join("confirmed"), *answer, LAUNCH).unwrap_or(false)
    } else {
        false
    };
    if !confirmed {
        if let Some((mut process, _)) = child {
            // Only the process we just spawned is eligible for termination.
            stop_child(&mut process)?;
        }
        move_tree(root, &new)?;
        move_tree(&backup, root)?;
        bail!("Updated application failed its first launch");
    }
    // A previous installation can be removed only if its inventory still
    // accounts for every path. Leave unknown files and the backup intact.
    validate_installed(&backup)?;
    fs::remove_dir_all(backup)?;
    for name in [
        "ready",
        "confirmed",
        "feed.json",
        "feed.sig",
        "payload.tar.gz",
        HELPER,
    ] {
        let _ = fs::remove_file(dir.join(name));
    }
    for path in [&old, &dir.join("new"), dir] {
        let _ = fs::remove_dir(path);
    }
    Ok(())
}
