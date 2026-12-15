//! Owner-only same-directory atomic exports shared by desktop and CLI.
use std::path::PathBuf;
static EXPORTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(4);

#[derive(Clone, Copy)]
enum Publication {
    Replace,
    CreateNew,
}

pub async fn write_export_file(path: PathBuf, content: String) -> Result<(), String> {
    let permit = EXPORTS
        .acquire()
        .await
        .map_err(|_| "Export service unavailable")?;
    publish(path, Publication::Replace, permit, move || Ok(content)).await
}

/// Atomic export for hosts that already dispatch synchronous file work off-thread.
pub fn write_export_file_sync(path: &std::path::Path, content: &[u8]) -> Result<(), String> {
    use std::io::Write;
    let _permit = EXPORTS.try_acquire().map_err(|_| "Export service busy")?;
    publish_sync(path, Publication::Replace, |file| file.write_all(content))
}

/// Explicit sensitive snapshots never replace an existing destination.
pub fn write_new_export_file_sync(path: &std::path::Path, content: &[u8]) -> Result<(), String> {
    use std::io::Write;
    let _permit = EXPORTS.try_acquire().map_err(|_| "Export service busy")?;
    publish_sync(path, Publication::CreateNew, |file| file.write_all(content))
}

/// Publishes a validated logical archive without replacing any existing destination.
/// File selection and plaintext confirmation belong to the host workflow.
/// Cancellation after worker admission is uncertain; inspect the destination before retrying.
pub async fn write_workspace_archive(
    path: PathBuf,
    capture: rustman_application::workspace_backup::WorkspaceCapture,
    policy: rustman_application::workspace_backup::ArchivePolicy,
) -> Result<(), String> {
    let permit = EXPORTS.try_acquire().map_err(|_| "Export service busy")?;
    publish(path, Publication::CreateNew, permit, move || {
        capture
            .encode_archive(policy)
            .map_err(|_| "Could not encode bounded workspace archive".into())
    })
    .await
}

async fn publish(
    path: PathBuf,
    mode: Publication,
    permit: tokio::sync::SemaphorePermit<'static>,
    content: impl FnOnce() -> Result<String, String> + Send + 'static,
) -> Result<(), String> {
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        use std::io::Write;
        let content = content()?;
        publish_sync(&path, mode, |file| file.write_all(content.as_bytes()))
    })
    .await
    .map_err(|_| "Export worker failed".to_string())?
}

fn publish_sync(
    path: &std::path::Path,
    mode: Publication,
    write: impl FnOnce(&mut std::fs::File) -> std::io::Result<()>,
) -> Result<(), String> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(std::path::Path::new("."));
    let temporary = parent.join(format!(
        ".rustman-export-{}.tmp",
        rustman_application::domain::ExecutionId::new()
    ));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let file = options.open(&temporary).map_err(|e| e.to_string())?;
    // Create the cleanup guard only after this operation owns the temporary file.
    let mut temporary = OwnedTemporary {
        path: temporary,
        remove_on_drop: true,
    };
    // Drop the open handle before path cleanup, including during unwinding.
    let mut file = file;
    write(&mut file).map_err(|e| e.to_string())?;
    file.sync_all().map_err(|e| e.to_string())?;
    drop(file);
    match mode {
        Publication::Replace => {
            std::fs::rename(&temporary.path, path).map(|()| temporary.remove_on_drop = false)
        }
        // Same-directory hard linking is atomic and cannot clobber a raced-in target.
        // Unsupported filesystems fail closed; never fall back to an overwriting rename.
        Publication::CreateNew => std::fs::hard_link(&temporary.path, path),
    }
    .map_err(|e| e.to_string())?;
    #[cfg(unix)]
    std::fs::File::open(parent)
        .and_then(|directory| directory.sync_all())
        .map_err(|_| {
            "Export published but directory sync failed; verify the file before retrying"
                .to_string()
        })?;
    Ok(())
}

struct OwnedTemporary {
    path: PathBuf,
    remove_on_drop: bool,
}
impl Drop for OwnedTemporary {
    fn drop(&mut self) {
        if self.remove_on_drop {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}
