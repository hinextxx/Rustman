//! Documentation commands cannot prepare or execute protocol operations.
use rustman_application::domain::{Revision, WorkspaceId, catalog::Member};

#[derive(Clone, Copy, Debug)]
pub enum NoteRevision {
    Request(Revision),
    Collection(Option<rustman_application::records::RecordRevision>),
}

#[derive(Clone)]
pub struct Command {
    pub operation: uuid::Uuid,
    pub workspace: WorkspaceId,
    pub target: Member,
    pub replacement: Option<(NoteRevision, String)>,
}
impl std::fmt::Debug for Command {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CatalogNotesCommand")
            .field("target", &self.target)
            .finish_non_exhaustive()
    }
}

#[derive(Clone)]
pub struct Notes {
    pub revision: NoteRevision,
    pub name: String,
    pub text: String,
}
impl std::fmt::Debug for Notes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CatalogNotes")
            .field("revision", &self.revision)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Debug)]
pub struct Update {
    pub operation: uuid::Uuid,
    pub result: Result<Notes, String>,
}
