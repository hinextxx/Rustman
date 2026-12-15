//! Commands carry frozen data and an explicit workspace, never an execution action.
use rustman_application::{
    domain::{CaptureId, WorkspaceId, response_capture::ResponseCapture},
    records::RecordRevision,
    response_captures::CaptureIndex,
};
use std::sync::Arc;

#[derive(Clone, Debug)]
pub enum Action {
    List,
    Save {
        expected: Option<RecordRevision>,
        capture: Arc<ResponseCapture>,
    },
    Inspect(CaptureId),
    Delete {
        expected: RecordRevision,
        id: CaptureId,
    },
}
#[derive(Clone, Debug)]
pub struct Command {
    pub operation: uuid::Uuid,
    pub workspace: WorkspaceId,
    pub action: Action,
}
#[derive(Clone, Debug)]
pub enum ResultData {
    Index(CaptureIndex),
    Capture(Arc<ResponseCapture>),
}
#[derive(Clone, Debug)]
pub struct Update {
    pub operation: uuid::Uuid,
    pub result: Result<ResultData, String>,
}
