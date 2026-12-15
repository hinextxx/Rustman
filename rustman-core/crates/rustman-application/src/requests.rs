//! Native request editing and explicit save policy, without transport execution or GUI state.
mod editor;
mod repository;
mod authoring;
pub mod table_exchange;

pub use authoring::{AuthoredRow, RequestAuthoring, RequestTable};

pub use editor::{CapturedRequest, RecoveryReceipt, RequestEditor, SaveReceipt};
pub(crate) use repository::{attach_authoring, imported_definition_mutation, imported_recovery_mutation};
pub use repository::{RecoveryDraft, RecoveryPage, RequestPage, RequestWorkspace, SavedRequest};
