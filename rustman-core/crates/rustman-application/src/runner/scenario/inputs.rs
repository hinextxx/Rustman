//! Scenario bindings participate in the ordinary run-local admission pipeline.
use super::CapturedScenario;
use crate::authentication::AuthenticationSession;
use crate::runner::{inputs::RuntimeInputs, preflight::InputRequirement};

impl CapturedScenario {
    pub fn input_requirements(&self) -> Result<Vec<InputRequirement>, String> {
        self.plan.input_requirements_with_bindings(&self.profile.steps)
    }

    pub fn runtime_input_requirements(
        &self,
        session: &AuthenticationSession,
    ) -> Result<Vec<InputRequirement>, String> {
        self.plan.runtime_input_requirements_with_bindings(session, &self.profile.steps)
    }

    pub fn check_inputs(&self, session: &AuthenticationSession, isolated: bool) -> Result<(), String> {
        self.plan.check_inputs_with_bindings(session, isolated, &self.profile.steps)
    }

    pub fn bind_inputs(
        &mut self,
        inputs: RuntimeInputs,
        session: &AuthenticationSession,
        isolated: bool,
    ) -> Result<AuthenticationSession, String> {
        self.plan.bind_inputs_with_bindings(inputs, session, isolated, &self.profile.steps)
    }
}
