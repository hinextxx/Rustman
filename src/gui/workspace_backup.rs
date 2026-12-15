//! Bounded host commands contain paths and consent, never archive record payloads.
use rustman_application::workspace_backup::{ArchivePolicy, CaptureOptions, CaptureSummary};
use std::path::PathBuf;

#[derive(Clone, Debug)]
pub enum BackupCommand {
    Export {
        path: PathBuf,
        policy: ArchivePolicy,
        extras: BackupExtras,
        session_generation: Option<u64>,
    },
    Inspect {
        path: PathBuf,
    },
    Restore {
        preview_id: uuid::Uuid,
        parent: PathBuf,
    },
    Discard {
        preview_id: uuid::Uuid,
    },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BackupExtras {
    pub host_state: bool,
    pub history: bool,
}

impl BackupExtras {
    pub(crate) fn capture_options(self, policy: ArchivePolicy) -> Result<CaptureOptions, String> {
        if policy == ArchivePolicy::Portable && self != Self::default() {
            return Err("Optional private data requires explicit plaintext export".into());
        }
        Ok(CaptureOptions {
            history: self.history,
            host_state: self.host_state,
            ..capture_options(policy)
        })
    }
}

#[derive(Clone, Debug)]
pub enum BackupUpdate {
    Exported,
    Preview {
        preview_id: uuid::Uuid,
        summary: CaptureSummary,
        policy: ArchivePolicy,
        options: CaptureOptions,
    },
    Restored {
        directory: PathBuf,
    },
    Failed {
        message: String,
    },
}

pub(crate) fn capture_options(policy: ArchivePolicy) -> CaptureOptions {
    CaptureOptions {
        recovery: policy == ArchivePolicy::Plaintext,
        history: false,
        host_state: false,
    }
}

pub(crate) const BACKUP_SCOPE: &str = "Includes persisted workspace settings, saved requests, collections, environments and Runner profiles. Plaintext also includes recovery drafts and desktop tabs. GUI preferences with network/industrial service definitions, and saved history with Runner summaries, are separate opt-ins for plaintext export. These may contain private input values. Save request edits before portable export. External files, runtime secrets, live connections and retained response traffic are excluded.";
