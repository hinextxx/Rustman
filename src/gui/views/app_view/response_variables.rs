use super::*;
use gpui_kit::component::{Disableable, input::Input, label::Label, select::Select};
use rustman_application::{
    domain::{EnvironmentId, RequestId, WorkspaceId},
    response_variables::{CapturedVariable, VariableAssignmentPlan, VariableDestination},
};
use std::sync::Arc;

pub(super) struct VariableState {
    operation: uuid::Uuid,
    workspace: (WorkspaceId, std::path::PathBuf),
    value: String,
    name: Entity<InputState>,
    destination: Entity<SelectState<SearchableVec<String>>>,
    choices: Vec<(String, VariableDestination)>,
    plan: Option<Arc<VariableAssignmentPlan>>,
    busy: bool,
    applied: bool,
    error: Option<String>,
}

impl VariableState {
    fn destination(&self, cx: &App) -> Option<VariableDestination> {
        let selected = self.destination.read(cx).selected_value()?;
        self.choices
            .iter()
            .find(|(label, _)| label == selected)
            .map(|(_, target)| *target)
    }
}

impl RustmanAppView {
    pub(super) fn open_response_variable(
        &mut self,
        value: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(workspace) = self.workspaces.identity() else {
            return;
        };
        let mut choices = Vec::new();
        if self.active_module == AppModule::Rest {
            if !self.flush_active_rest_request(cx) {
                return;
            }
            if let Ok(id) = self.rest.active_request_id.parse::<RequestId>() {
                choices.push((
                    format!("REST draft: {} [{id}]", self.active_request().name),
                    VariableDestination::RequestDraft(id),
                ));
            }
        }
        choices.extend(self.snapshot.environments.iter().filter_map(|env| {
            env.id.parse::<EnvironmentId>().ok().map(|id| {
                (
                    format!("Environment: {} [{id}]", env.name),
                    VariableDestination::Environment(id),
                )
            })
        }));
        if choices.is_empty() {
            self.set_local_error_message(
                "Create an environment or open a REST request to assign a variable",
                cx,
            );
            return;
        }
        let name = cx.new(|cx| {
            InputState::new(window, cx)
                .localized_placeholder("Variable name", window, cx)
                .validate(|name, _| name.len() <= 128)
        });
        let destination = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(
                    choices
                        .iter()
                        .map(|(label, _)| label.clone())
                        .collect::<Vec<_>>(),
                ),
                Some(IndexPath::default()),
                window,
                cx,
            )
            .searchable(true)
        });
        let state = cx.new(|_| VariableState {
            operation: uuid::Uuid::new_v4(),
            workspace,
            value,
            name,
            destination,
            choices,
            plan: None,
            busy: false,
            applied: false,
            error: None,
        });
        self.response_variable = Some(state.downgrade());
        let owner = cx.entity();
        self.open_deferred_dialog(cx, move |dialog, window, cx| {
            let layout = ui_layout::DialogLayout::new(window.viewport_size(), px(760.));
            let data = state.read(cx);
            let disabled = data.busy || data.applied;
            let preview = data.value.chars().take(400).collect::<String>();
            let mut body = layout.content().gap_2()
                .child(Label::new("Frozen JSON scalar. Strings are decoded; number spellings, booleans and null are retained as text. Review before assignment: values may contain secrets or template expressions.").text_sm().whitespace_normal())
                .child(Label::new(format!("Value: {} bytes; preview{}: {}", data.value.len(), if preview.len() < data.value.len() { " (first 400 characters)" } else { "" }, preview)).whitespace_normal())
                .child(Label::new(tr("Destination"))).child(Select::new(&data.destination).disabled(disabled).w_full())
                .child(Input::new(&data.name).disabled(disabled).w_full())
                .child(Label::new("REST destination changes only the draft, with normal recovery autosave; explicit request Save is still required. Environment destination saves plaintext immediately on confirmation. This never creates a session credential, sends a request, or runs a script.").text_sm().whitespace_normal())
                .child(Button::new("review-response-variable").label(tr("Review assignment")).disabled(disabled).on_click({ let owner = owner.clone(); let state = state.clone(); move |_, _, cx| owner.update(cx, |this, cx| this.review_response_variable(&state, cx)) }));
            if data.busy { body = body.child(tr("Waiting for application...")); }
            if let Some(error) = &data.error { body = body.child(Label::new(error.clone()).whitespace_normal()); }
            if data.applied { body = body.child("Variable assigned. No request was sent. Close this dialog when finished."); }
            if let Some(plan) = &data.plan {
                body = body.child(Label::new(format!("{} '{}' in '{}'. {} bytes. Existing enabled state: {}.", if plan.replaces() { "Replace" } else { "Create" }, plan.name(), plan.target_name(), plan.value_bytes(), if plan.enabled() { "enabled" } else { "disabled (preserved)" })).whitespace_normal())
                    .child(Button::new("confirm-response-variable").label(match plan.destination() {
                        VariableDestination::RequestDraft(_) => if plan.replaces() { "Confirm overwrite in draft" } else { "Confirm add to draft" },
                        VariableDestination::Environment(_) => if plan.replaces() { "Confirm overwrite and save environment" } else { "Confirm add and save environment" },
                    }).primary().disabled(disabled).on_click({ let owner = owner.clone(); let state = state.clone(); move |_, _, cx| owner.update(cx, |this, cx| this.confirm_response_variable(&state, cx)) }));
            }
            layout.frame(dialog).title(tr("Assign response value")).child(layout.scrolling_form(px(430.)).child(body))
        });
    }

    fn variable_assignment_current(
        &mut self,
        state: &Entity<VariableState>,
        cx: &mut Context<Self>,
    ) -> bool {
        let data = state.read(cx);
        if data.busy || data.applied {
            return false;
        }
        if self.workspaces.identity().as_ref() != Some(&data.workspace)
            || self.workspaces.frozen
            || self.shutdown_pending
        {
            self.set_local_error_message("Workspace changed; reopen response value assignment", cx);
            return false;
        }
        true
    }

    fn review_response_variable(&mut self, state: &Entity<VariableState>, cx: &mut Context<Self>) {
        if !self.variable_assignment_current(state, cx) {
            return;
        }
        let data = state.read(cx);
        let Some(destination) = data.destination(cx) else {
            return;
        };
        let operation = uuid::Uuid::new_v4();
        let variable = CapturedVariable {
            name: data.name.read(cx).value().to_string(),
            value: data.value.clone(),
        };
        if self.queue_gui_intent(
            GuiIntent::PreviewResponseVariable {
                operation,
                workspace: data.workspace.0,
                destination,
                variable,
            },
            cx,
        ) {
            state.update(cx, |state, cx| {
                state.operation = operation;
                state.busy = true;
                state.plan = None;
                state.error = None;
                cx.notify();
            });
        }
    }

    fn confirm_response_variable(&mut self, state: &Entity<VariableState>, cx: &mut Context<Self>) {
        if !self.variable_assignment_current(state, cx) {
            return;
        }
        let data = state.read(cx);
        let Some(plan) = data.plan.clone() else {
            return;
        };
        if Some(plan.destination()) != data.destination(cx)
            || plan.name() != data.name.read(cx).value().trim()
        {
            state.update(cx, |state, cx| {
                state.plan = None;
                state.error = Some("Destination or name changed; review again".into());
                cx.notify();
            });
            return;
        }
        let operation = uuid::Uuid::new_v4();
        if self.queue_gui_intent(GuiIntent::ApplyResponseVariable { operation, plan }, cx) {
            state.update(cx, |state, cx| {
                state.operation = operation;
                state.busy = true;
                state.error = None;
                cx.notify();
            });
        }
    }

    pub(super) fn apply_response_variable_preview(
        &mut self,
        operation: uuid::Uuid,
        result: Result<Arc<VariableAssignmentPlan>, String>,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = self
            .response_variable
            .as_ref()
            .and_then(WeakEntity::upgrade)
        else {
            return;
        };
        if state.read(cx).operation != operation
            || self.workspaces.identity().as_ref() != Some(&state.read(cx).workspace)
        {
            return;
        }
        state.update(cx, |state, cx| {
            state.busy = false;
            match result {
                Ok(plan) => state.plan = Some(plan),
                Err(error) => state.error = Some(error),
            }
            cx.notify();
        });
        cx.notify();
    }

    pub(super) fn apply_response_variable_result(
        &mut self,
        operation: uuid::Uuid,
        result: Result<(), String>,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = self
            .response_variable
            .as_ref()
            .and_then(WeakEntity::upgrade)
        else {
            return;
        };
        if state.read(cx).operation != operation
            || self.workspaces.identity().as_ref() != Some(&state.read(cx).workspace)
        {
            return;
        }
        state.update(cx, |state, cx| {
            state.busy = false;
            state.plan = None;
            match result {
                Ok(()) => state.applied = true,
                Err(error) => state.error = Some(error),
            }
            cx.notify();
        });
        cx.notify();
    }
}
