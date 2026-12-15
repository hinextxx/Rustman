//! Typed, value-free diagnostics. Unknown is preferable to guessing from error strings.
use super::{rules::RuleOutcome, scenario::scopes::Cleanup, StepCompletion, StepStatus};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailureStage {
    None,
    Preparation,
    Transport,
    Protocol,
    BusinessRule,
    Deadline,
    Canceled,
    Skipped,
    #[default]
    Unknown,
}
impl FailureStage {
    pub(super) fn completion(value: &StepCompletion) -> Self {
        match value.status {
            StepStatus::Passed => Self::None,
            StepStatus::TimedOut => Self::Deadline,
            StepStatus::Canceled => Self::Canceled,
            StepStatus::Skipped => Self::Skipped,
            StepStatus::Failed if value.failed_tests > 0 || value.rules.iter().any(|r| r.outcome != RuleOutcome::Passed) => Self::BusinessRule,
            StepStatus::Failed => value.failure_stage,
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StepDiagnostic {
    /// Zero-based authored position, not a request ID shared by repeated steps.
    pub position: usize,
    pub iteration: u16,
    pub dataset_row: Option<u16>,
    pub failure: FailureStage,
    /// None means the step was skipped and no cleanup was requested.
    pub cleanup: Option<Cleanup>,
}
