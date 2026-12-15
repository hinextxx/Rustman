//! Correlated import messages. Source contents are never included in Debug output.
use rustman_application::import::{catalog::Catalog, openapi_catalog::Inspection};
use rustman_application::{
    domain::WorkspaceId,
    exchange::ExchangePreview,
    import::review::{Diagnostic, Format},
};
use std::sync::Arc;

#[derive(Debug, Clone)]
pub struct EntrySelection {
    pub catalog: Arc<Catalog>,
    pub selected: Vec<usize>,
}

#[derive(Clone)]
pub struct Source {
    pub files: Vec<(String, String)>,
}

impl std::fmt::Debug for Source {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ImportSource")
            .field("files", &self.files.len())
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone)]
pub enum Command {
    ExploreCatalog {
        format: Format,
        operation: uuid::Uuid,
        workspace: WorkspaceId,
        source: Source,
    },
    InspectEntry {
        operation: uuid::Uuid,
        workspace: WorkspaceId,
        catalog: Arc<Catalog>,
        index: usize,
    },
    Load {
        operation: uuid::Uuid,
        workspace: WorkspaceId,
        path: std::path::PathBuf,
        format: Format,
    },
    Preview {
        operation: uuid::Uuid,
        workspace: WorkspaceId,
        source: Source,
        format: Format,
        as_copies: bool,
        selection: Option<EntrySelection>,
    },
    Apply {
        operation: uuid::Uuid,
        workspace: WorkspaceId,
    },
    Cancel {
        operation: uuid::Uuid,
    },
}

#[derive(Debug, Clone)]
pub struct Report {
    pub preview: Option<ExchangePreview>,
    pub diagnostics: Vec<Diagnostic>,
    pub error: Option<String>,
}

#[derive(Debug, Clone)]
pub struct Failure {
    pub message: String,
    pub reload_required: bool,
}

#[derive(Debug, Clone)]
pub enum Update {
    Explored {
        operation: uuid::Uuid,
        result: Result<Arc<Catalog>, String>,
    },
    Inspected {
        operation: uuid::Uuid,
        index: usize,
        result: Result<Inspection, String>,
    },
    Loaded {
        operation: uuid::Uuid,
        result: Result<Source, String>,
    },
    Reviewed {
        operation: uuid::Uuid,
        report: Report,
    },
    Applied {
        operation: uuid::Uuid,
        result: Result<String, Failure>,
    },
}
