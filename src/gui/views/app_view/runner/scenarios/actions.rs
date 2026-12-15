//! GUI projection of application-owned action capabilities.
use super::*;
use rustman_application::runner::scenario::capabilities::{self, ActionKind};

pub(super) fn actions(protocol: RunProtocol) -> Vec<&'static str> {
    capabilities::available(protocol, None)
        .iter()
        .map(|kind| kind.label())
        .collect()
}
pub(super) fn source_actions(protocol: RunProtocol, source: &ScenarioSource) -> Vec<&'static str> {
    capabilities::available(protocol, Some(source))
        .iter()
        .map(|kind| kind.label())
        .collect()
}
pub(super) fn action_label(action: &StepAction) -> &'static str {
    ActionKind::of(action).label()
}
pub(super) fn action_value(label: &str) -> Result<StepAction, String> {
    ActionKind::from_label(label)
        .map(ActionKind::default_action)
        .ok_or_else(|| "Choose a supported step action".into())
}
