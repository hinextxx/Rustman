use rustman_application::{
    domain::ExecutionId,
    runner::{RunCatalog, RunProgress, RunReport},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunKind { Collection, Scenario }
impl RunKind {
    pub fn label(self) -> &'static str {
        match self { Self::Collection => "Collection", Self::Scenario => "Scenario" }
    }
}

#[derive(Clone, Debug)]
pub enum RunnerUpdate {
    ScenarioReview(rustman_application::runner::scenario::review::ScenarioReview),
    Scenarios { profiles: rustman_application::runner::scenario::profiles::ScenarioProfiles, selected: Option<rustman_application::domain::RunProfileId>, open: bool },
    ScenarioInputsRequired { write_review: Option<Box<rustman_application::domain::scenario::ScenarioProfile>>, requirements: Vec<rustman_application::runner::preflight::InputRequirement>, id: rustman_application::domain::RunProfileId },
    ScenarioFinished(Box<rustman_application::runner::scenario::ScenarioReport>),
    ScenarioReports(Vec<rustman_application::runner::scenario::ScenarioReport>),
    InputsRequired {
        requirements: Vec<rustman_application::runner::preflight::InputRequirement>,
        draft: Box<rustman_application::runner::RunProfile>,
    },
    Reports(Vec<RunReport>),
    Catalog { catalog: RunCatalog, profiles: rustman_application::runner::profiles::ProfileSet, loaded: Option<Box<rustman_application::runner::RunProfile>> },
    Profiles { profiles: rustman_application::runner::profiles::ProfileSet, selected: Option<rustman_application::domain::RunProfileId> },
    Started { progress: RunProgress, kind: RunKind },
    Progress(RunProgress),
    Finished(Box<RunReport>),
    Failed { id: ExecutionId, message: String },
}
