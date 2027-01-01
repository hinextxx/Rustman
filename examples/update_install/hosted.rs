//! Native package evidence for GitHub-hosted release builds only.
//! The old app is the exercise process. The new app is the unmodified
//! desktop rebuilt from the job's full update and checked against provenance.
use super::{acceptance, install, make_app, workspace::Workspace, APP, COOKIE, FIXTURE, MARKER};
use anyhow::{ensure, Context, Result};
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    io::{self, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};
use uuid::Uuid;

#[allow(dead_code)]
#[path = "../../src/updater/feed.rs"]
mod feed;
#[allow(dead_code)]
#[path = "../../src/updater/layout.rs"]
mod layout;
#[path = "../../src/updater/package.rs"]
mod package;

const VERSION: &str = env!("CARGO_PKG_VERSION");

pub(super) fn executable(root: &Path) -> PathBuf {
    layout::executable(root)
}

fn worker(root: &Path) -> PathBuf {
    root.join(if cfg!(target_os = "macos") {
        "Contents/Resources/rustman-storaged"
    } else if cfg!(windows) {
        "rustman-storaged.exe"
    } else {
        "rustman-storaged"
    })
}

fn archive() -> Result<(PathBuf, &'static str)> {
    let workspace = PathBuf::from(env::var_os("GITHUB_WORKSPACE").context("Missing workspace")?)
        .canonicalize()?;
    ensure!(
        env::var("GITHUB_ACTIONS").as_deref() == Ok("true")
            && env::var("RUNNER_ENVIRONMENT").as_deref() == Ok("github-hosted")
            && !layout::development_build()
            && workspace == Path::new(env!("CARGO_MANIFEST_DIR")).canonicalize()?
            && acceptance()? == workspace.join("acceptance"),
        "Native package exercise requires an isolated GitHub-hosted runner"
    );
    let target = layout::platform().context("Unsupported platform")?;
    let file = acceptance()?
        .join("download")
        .join(format!("Rustman-{VERSION}-{target}.full.tar.gz"));
    ensure!(
        file.canonicalize()? == file
            && fs::symlink_metadata(&file)?.is_file()
            && (1..=512 << 20).contains(&fs::metadata(&file)?.len()),
        "Expected the native full update from this packaging job"
    );
    Ok((file, target))
}

pub(super) fn verify(dir: &Path, app: &Path) -> Result<()> {
    let (file, platform) = archive()?;
    ensure!(app.starts_with(dir) && app.canonicalize()? == app);
    package::check_file(
        &file,
        fs::metadata(&file)?.len(),
        &fs::read_to_string(dir.join("candidate.sha256"))?,
    )?;
    package::verify_tree(&file, app, VERSION, platform, None)?;
    #[cfg(target_os = "macos")]
    layout::verify_bundle(app, VERSION)?;
    Ok(())
}

// Probe the runner independently before attempting a launch. A product
// failure, crash or timeout must never be interpreted as missing graphics.
fn graphics() -> Result<Option<&'static str>> {
    #[cfg(target_os = "macos")]
    {
        let metal = Command::new("swift")
            .args([
                "-e",
                "import Metal; print(MTLCreateSystemDefaultDevice() != nil)",
            ])
            .output()?;
        ensure!(metal.status.success(), "Metal probe failed");
        match std::str::from_utf8(&metal.stdout)?.trim() {
            "false" => return Ok(Some("unavailable-no-metal")),
            "true" => {}
            _ => anyhow::bail!("Unexpected Metal probe response"),
        }
    }
    #[cfg(windows)]
    {
        let session = Command::new("pwsh")
            .args(["-NoProfile", "-Command", "[Environment]::UserInteractive"])
            .output()?;
        ensure!(session.status.success(), "Windows session probe failed");
        match std::str::from_utf8(&session.stdout)?.trim() {
            "False" => return Ok(Some("unavailable-no-windows-display")),
            "True" => {}
            _ => anyhow::bail!("Unexpected session probe response"),
        }
    }
    #[cfg(target_os = "linux")]
    ensure!(env::var_os("DISPLAY").is_some(), "Xvfb is required");
    Ok(None)
}

fn isolated(exe: &Path, dir: &Path) -> Command {
    let mut cmd = Command::new(exe);
    for (name, _) in env::vars_os() {
        let key = name.to_string_lossy();
        if key.starts_with("RUSTMAN_")
            || matches!(key.as_ref(), "GH_TOKEN" | "GITHUB_TOKEN" | "GPUI_HEADLESS")
        {
            cmd.env_remove(name);
        }
    }
    cmd.current_dir(dir)
        .env("RUSTMAN_LOG_DIR", dir.join("logs"))
        .env("RUSTMAN_GUI_STORAGE_DIR", dir.join("workspace"));
    cmd
}

fn rollback(dir: &Path, desktop_available: bool) -> Result<PathBuf> {
    let app = dir.join(APP);
    let id = Uuid::new_v4().to_string();
    fs::write(dir.join("cookie"), &id)?;
    make_app(&app, &format!("{id}-old"))?;
    let mut cmd = isolated(&executable(&app), dir);
    let blocked = if desktop_available {
        dir.join("workspace/migration-targets")
    } else {
        dir.join("blocked")
    };
    fs::File::create_new(&blocked)?.write_all(b"existing data")?;
    // A regular file cannot be used as a directory. Without a display,
    // fail before GPUI initialization, after claiming the launch challenge.
    if !desktop_available {
        cmd.env("RUSTMAN_LOG_DIR", &blocked);
    }
    let result = cmd
        .arg("install")
        .env(FIXTURE, dir)
        .env(COOKIE, &id)
        .env("RUSTMAN_ACCEPTANCE_ROOT", acceptance()?)
        .stderr(Stdio::from(fs::File::create_new(dir.join("stderr"))?))
        .status()?;
    let start = Instant::now();
    while result.success() && !fs::read_to_string(dir.join("launched")).is_ok_and(|v| v == "old") {
        ensure!(
            start.elapsed() < Duration::from_secs(90),
            "Blocked launch must exit and roll back before the helper's 120-second deadline"
        );
        thread::sleep(Duration::from_millis(100));
    }
    let stderr = fs::read_to_string(dir.join("stderr"))?;
    ensure!(result.success(), "Installer handoff failed: {stderr}");
    let stage = dir.join(fs::read_to_string(dir.join("stage"))?);
    ensure!(stage.canonicalize()?.parent() == Some(dir));
    ensure!(
        fs::read_to_string(app.join(MARKER))? == format!("{id}-old")
            && fs::read(&blocked)? == b"existing data"
            && stage.join("ready").is_file()
            && !stage.join("pending").exists()
            && !stage.join("confirmed").exists()
            && !stage.join("old").join(APP).exists(),
        "Expected consumption of the challenge and rollback to the original installation"
    );
    if desktop_available {
        let log = fs::read_to_string(dir.join("logs/rustman-gui.log"))?;
        ensure!(
            log.contains("GUI: on_finish_launching")
                && !log.contains("GUI: panic:")
                && !log.contains("GUI: window opened"),
            "Blocked workspace did not shut down cleanly: {log}"
        );
    } else {
        ensure!(
            stderr.contains("Cannot create GUI log directory"),
            "{stderr}"
        );
    }
    fs::remove_file(blocked)?;
    let restored = stage.join("new").join(APP);
    verify(dir, &restored)?;
    Ok(restored)
}

// Use the installer's own private pipe protocol. Keep the child handle to
// terminate exactly this client after its workspace and first frame are live.
fn first_frame(dir: &Path, candidate: &Path, workspace: &Workspace) -> Result<()> {
    let run = dir.join("healthy");
    fs::create_dir(&run)?;
    let app = run.join(APP);
    fs::rename(candidate, &app)?;
    let name = format!(".rustman-update-{}", Uuid::new_v4().simple());
    let stage = run.join(&name);
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(&stage)?;
    let mut cmd = isolated(&executable(&app), dir);
    cmd.current_dir(&run)
        .arg("--rustman-update-first-launch")
        .arg(name)
        .env("RUSTMAN_LOG_DIR", run.join("logs"));
    let (mut child, answer) = install::start(cmd, &stage, "pending")?;
    let confirmed = install::acknowledged(
        &mut child,
        &stage.join("confirmed"),
        answer,
        Duration::from_secs(120),
    );
    if matches!(confirmed, Ok(true)) {
        // The first healthy frame must not be immediately followed by an exit.
        thread::sleep(Duration::from_millis(500));
    }
    // GPUI also has a headless backend. Require an actual X11 window owned
    // by the spawned process, even if the runner supports software rendering.
    #[cfg(target_os = "linux")]
    let window = Command::new("xprop")
        .args(["-name", "Rustman", "_NET_WM_PID"])
        .output();
    let alive = child.try_wait()?.is_none();
    install::stop_child(&mut child)?;
    let log = fs::read_to_string(run.join("logs/rustman-gui.log"))?;
    ensure!(
        confirmed?
            && alive
            && !stage.join("pending").exists()
            && log.contains("GUI: window init complete")
            && !log.contains("GUI: panic:")
            && dir.join("workspace/migration-targets").is_dir()
            && dir.join("workspace/migration-backups").is_dir()
            && fs::metadata(dir.join("workspace/rustman.db"))?.len() > 0,
        "Desktop did not confirm its first frame with a healthy workspace: {log}"
    );
    #[cfg(target_os = "linux")]
    {
        let property = window?;
        ensure!(
            property.status.success()
                && std::str::from_utf8(&property.stdout)?.trim()
                    == format!("_NET_WM_PID(CARDINAL) = {}", child.id()),
            "No X11 window owned by the candidate"
        );
    }
    verify(dir, &app)?;
    workspace.verify(&worker(&app), &dir.join("workspace"))
}

pub(super) fn exercise(parent: &Path) -> Result<()> {
    let (file, platform) = archive()?;
    let proof = parent.join("verification/package-provenance.json");
    let source = env::var("GITHUB_SHA")?;
    let evidence: serde_json::Value = serde_json::from_slice(&fs::read(&proof)?)?;
    ensure!(
        evidence["source_commit"] == source,
        "Stale package evidence"
    );
    let sandbox = tempfile::Builder::new()
        .prefix("installation-exercise-")
        .tempdir_in(parent)?;
    let dir = sandbox.path();
    let mut hash = Sha256::new();
    io::copy(&mut fs::File::open(&file)?, &mut hash)?;
    let sha256 = format!("{:x}", hash.finalize());
    fs::write(dir.join("candidate.sha256"), &sha256)?;
    fs::create_dir(dir.join("candidate"))?;
    let app = dir.join("candidate").join(APP);
    package::reconstruct(&file, dir, &app, VERSION, platform, None)?;
    verify(dir, &app)?;
    ensure!(Command::new("python")
        .args(["-B", "scripts/rustman/package_evidence.py", "verify"])
        .arg(&app)
        .arg("--manifest")
        .arg(&proof)
        .status()?
        .success());
    let previous_workspace_readback =
        env::var("GITHUB_EVENT_NAME")? == "push" && env::var("GITHUB_REF")? == "refs/heads/main";
    // Pass the runner's native path spelling to the external download tools,
    // which do not consistently accept the Windows extended path prefix.
    let previous = PathBuf::from(env::var("GITHUB_WORKSPACE")?)
        .join("acceptance")
        .join(dir.file_name().context("Missing exercise directory")?)
        .join("previous");
    if previous_workspace_readback {
        ensure!(
            Command::new("python")
                .args(["-B", "scripts/rustman/previous_installation.py"])
                .arg(&previous)
                .args([platform, VERSION])
                .status()?
                .success(),
            "Could not authenticate and reconstruct the previous installation"
        );
        ensure!(previous.canonicalize()? == dir.join("previous"));
    }
    let seed = worker(if previous_workspace_readback {
        &previous
    } else {
        &app
    });
    let workspace = dir.join("workspace");
    fs::create_dir(&workspace)?;
    fs::create_dir(dir.join("logs"))?;
    let store = Workspace::create(&seed, &worker(&app), &workspace)?;
    store.verify(&worker(&app), &workspace)?;
    if previous_workspace_readback {
        store.verify(&seed, &workspace)?;
    }
    let identity = isolated(&executable(&app), dir)
        .arg("--build-identity")
        .output()?;
    ensure!(
        identity.status.success() && std::str::from_utf8(&identity.stdout)?.trim() == "desktop"
    );
    let unavailable = graphics()?;
    let candidate = rollback(dir, unavailable.is_none())?;
    store.verify(&worker(&candidate), &workspace)?;
    if previous_workspace_readback {
        store.verify(&seed, &workspace)?;
    }
    if unavailable.is_none() {
        first_frame(dir, &candidate, &store)?;
        if previous_workspace_readback {
            store.verify(&seed, &workspace)?;
        }
    }
    let rollback = if unavailable.is_none() {
        "blocked-workspace"
    } else {
        "blocked-log-directory"
    };
    let frame = unavailable.unwrap_or("confirmed");
    let result = serde_json::json!({
        "source_commit": source, "version": VERSION, "platform": platform,
        "archive_sha256": sha256, "rollback": rollback, "first_frame": frame,
        "workspace_preserved": true, "previous_workspace_readback": previous_workspace_readback,
    });
    fs::write(
        parent.join("verification/native-update.json"),
        serde_json::to_vec_pretty(&result)?,
    )?;
    let summary = format!("Native update on {platform} · package verified · {rollback} rollback passed · saved request and draft preserved · first frame {frame}");
    println!("{summary}");
    writeln!(
        fs::OpenOptions::new()
            .append(true)
            .open(env::var("GITHUB_STEP_SUMMARY")?)?,
        "{summary}"
    )?;
    Ok(())
}
