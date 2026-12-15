use super::*;
use std::collections::HashSet;
use super::super::industrial::simulation::SimulationEditor;
use rustman_iot_api::simulation::{SimulationCapabilities, SimulationRule};

#[derive(Clone, PartialEq, Eq)]
pub(super) struct PointMutationScope {
    workspace: Option<(rustman_application::domain::WorkspaceId, std::path::PathBuf)>,
    pub(super) profile: IndustrialSimulatorProfileDraft,
}

impl PointMutationScope {
    fn check(&self, current: &Self, workspace_blocked: bool, simulator_locked: bool) -> Result<(), String> {
        if workspace_blocked {
            return Err("The workspace is changing; reopen the point action".into());
        }
        if simulator_locked {
            return Err("Stop the industrial simulator before editing its data model".into());
        }
        if self != current {
            return Err("The workspace, profile, or point definitions changed; review the action again".into());
        }
        Ok(())
    }
}

impl RustmanAppView {
    pub(super) fn check_service_point_action_scope(
        &self, scope: &PointMutationScope, cx: &Context<Self>,
    ) -> Result<(), String> {
        if self.local_services.industrial_points_table.read(cx).delegate().editing.is_some() {
            return Err("Submit or cancel the point cell before changing definitions".into());
        }
        self.check_industrial_point_scope(scope, cx)
    }

    pub(super) fn preflight_industrial_points(
        &self, scope: &PointMutationScope, points: &[IndustrialSimulatorPointDraft], cx: &Context<Self>,
    ) -> Result<(), String> {
        self.check_industrial_point_scope(scope, cx)?;
        let workspace = self.workspaces.identity().ok_or("Wait for the workspace to finish loading")?.0;
        let session = crate::gui::native_session::with_industrial_points(
            self.gui_session_data(cx), &scope.profile.protocol, &scope.profile.id, points.to_vec(),
        ).map_err(|error| error.to_string())?;
        crate::gui::native_session::preflight_session(workspace, &session).map_err(|error| error.to_string())
    }

    pub(super) fn admit_industrial_points(
        &mut self, scope: &PointMutationScope, points: Vec<IndustrialSimulatorPointDraft>, cx: &mut Context<Self>,
    ) -> Result<(), String> {
        self.preflight_industrial_points(scope, &points, cx)?;
        let mode = self.local_services.active_industrial_kind;
        self.local_services.industrial_points.insert(mode, points);
        self.store_industrial_profile_editor(mode, cx);
        Ok(())
    }

    pub(super) fn confirm_industrial_point_reset(&mut self, cx: &mut Context<Self>) {
        let scope = self.industrial_point_scope(cx);
        if let Err(error) = self.check_service_point_action_scope(&scope, cx) {
            self.set_local_error_message(error, cx); return;
        }
        let owner = cx.entity();
        self.open_deferred_confirmation(cx, move |dialog, _, _| {
            let scope = scope.clone(); let owner = owner.clone();
            dialog.title(tr("Reset point definitions"))
                .child(Label::new("Replace every point in this profile with the built-in definitions? Custom values and rules will be removed.").whitespace_normal())
                .confirm().button_props(DialogButtonProps::default().show_cancel(true).ok_text(tr("Reset points")))
                .on_ok(move |_, window, cx| owner.update(cx, |this, cx| {
                    if let Err(error) = this.check_service_point_action_scope(&scope, cx) {
                        this.set_local_error_message(error, cx); return false;
                    }
                    let defaults = default_industrial_simulator_profile(&scope.profile.protocol).points;
                    let result = definitions::reset(&defaults, &scope.profile.protocol)
                        .and_then(|points| this.admit_industrial_points(&scope, points, cx));
                    if let Err(error) = result { this.set_local_error_message(error, cx); return false; }
                    this.finish_industrial_point_mutation(window, cx);
                    this.set_local_toast_message("Point defaults applied; saving GUI draft...", cx);
                    true
                }))
        });
    }

    pub(super) fn industrial_point_scope(&self, cx: &Context<Self>) -> PointMutationScope {
        PointMutationScope {
            workspace: self.workspaces.identity(),
            profile: self.current_industrial_profile_draft(
                self.local_services.active_industrial_kind, cx,
            ),
        }
    }

    pub(super) fn check_industrial_point_scope(
        &self,
        scope: &PointMutationScope,
        cx: &Context<Self>,
    ) -> Result<(), String> {
        scope.check(&self.industrial_point_scope(cx),
            self.workspaces.frozen || self.workspaces.recovery, self.modbus_transport_locked(true))
    }

    pub(super) fn confirm_industrial_point_deletion(&mut self, ids: HashSet<String>, cx: &mut Context<Self>) {
        let scope = self.industrial_point_scope(cx);
        if let Err(error) = self.check_service_point_action_scope(&scope, cx) {
            self.set_local_error_message(error, cx);
            return;
        }
        if ids.is_empty() {
            self.set_local_error_message("Select at least one point to delete", cx);
            return;
        }
        let names = scope.profile.points.iter().filter(|p| ids.contains(&p.id))
            .take(8).map(|p| format!("- {} ({})", definition_exchange::preview_text(&p.name), definition_exchange::preview_text(&p.target)))
            .collect::<Vec<_>>().join("\n");
        let table = self.local_services.industrial_points_table.read(cx).delegate();
        let hidden = ids.iter().filter(|id| !table.visible_ids().contains(id)).count();
        let preview = format!("Delete {} selected point definitions ({hidden} hidden by filters)?\n\n{}\n\nThis removes saved definitions, not remote device data.", ids.len(), names);
        let owner = cx.entity();
        self.open_deferred_confirmation(cx, move |dialog, window, _| {
            let layout = ui_layout::DialogLayout::new(window.viewport_size(), px(540.));
            let scope = scope.clone();
            let ids = ids.clone();
            let owner = owner.clone();
            layout.frame(dialog).title(tr("Delete point definitions"))
                .child(layout.scrolling_form(px(240.)).child(Label::new(preview.clone()).whitespace_normal()))
                .confirm()
                .button_props(DialogButtonProps::default().show_cancel(true)
                    .ok_text(tr("Delete points")).cancel_text(tr("Cancel")))
                .on_ok(move |_, window, cx| {
                    owner.update(cx, |this, cx| {
                        if let Err(error) = this.check_service_point_action_scope(&scope, cx) {
                            this.set_local_error_message(error, cx);
                            return false;
                        }
                        let mode = this.local_services.active_industrial_kind;
                        let points = this.local_services.industrial_points.entry(mode).or_default();
                        let remaining = match definitions::deleted(points, &ids) {
                            Ok(points) => points,
                            Err(error) => { this.set_local_error_message(error, cx); return false; }
                        };
                        if let Err(error) = this.admit_industrial_points(&scope, remaining, cx) {
                            this.set_local_error_message(error, cx); return false;
                        }
                        this.finish_industrial_point_mutation(window, cx);
                        this.set_local_toast_message(format!("Deleted {} point definitions", ids.len()), cx);
                        true
                    })
                })
        });
    }

    pub(in crate::gui::views::app_view) fn duplicate_selected_industrial_points(
        &mut self, window: &mut Window, cx: &mut Context<Self>,
    ) {
        self.duplicate_industrial_points(self.local_services.selected_industrial_points.clone(), window, cx);
    }

    pub(super) fn duplicate_industrial_points(
        &mut self, ids: HashSet<String>, window: &mut Window, cx: &mut Context<Self>,
    ) {
        let scope = self.industrial_point_scope(cx);
        if let Err(error) = self.check_service_point_action_scope(&scope, cx) {
            self.set_local_error_message(error, cx); return;
        }
        match definitions::duplicated(&scope.profile.points, &ids) {
            Ok((points, selected)) => {
                let focused = points.iter().find(|point| selected.contains(&point.id)).map(|point| point.id.clone());
                if let Err(error) = self.admit_industrial_points(&scope, points, cx) {
                    self.set_local_error_message(error, cx); return;
                }
                self.finish_industrial_point_mutation(window, cx);
                self.restore_industrial_point_selection(selected, focused, window, cx);
                self.set_local_toast_message("Copies are disabled; review their addresses before enabling", cx);
            }
            Err(error) => self.set_local_error_message(error, cx),
        }
    }

    fn restore_industrial_point_selection(
        &mut self, ids: HashSet<String>, focus: Option<String>, window: &mut Window, cx: &mut Context<Self>,
    ) {
        self.local_services.selected_industrial_points = ids;
        self.sync_industrial_point_selection(cx);
        let points = &self.local_services.industrial_points[&self.local_services.active_industrial_kind];
        if let Some(index) = focus.and_then(|id| points.iter().position(|point| point.id == id)) {
            self.select_industrial_simulator_point(index, window, cx);
            self.local_services.industrial_points_table.update(cx, |table, cx| { if let Some(index) = table.delegate().source_to_visible(index) { table.set_selected_row(index, cx); } else { table.clear_selection(cx); } });
        }
    }

    fn apply_industrial_point_patch(
        &mut self, scope: &PointMutationScope, ids: &HashSet<String>, patch: &definitions::Patch,
        window: &mut Window, cx: &mut Context<Self>,
    ) -> Result<(), String> {
        self.check_service_point_action_scope(scope, cx)?;
        if patch.enabled.is_none() && patch.device_id.is_none() && patch.simulation.is_none() {
            return Err("Choose at least one field to change".into());
        }
        let mode = self.local_services.active_industrial_kind;
        let points = definitions::patched(&scope.profile.points, ids, patch, mode.key())?;
        let focused = self.local_services.selected_industrial_point
            .and_then(|index| scope.profile.points.get(index)).map(|point| point.id.clone());
        self.admit_industrial_points(scope, points, cx)?;
        self.finish_industrial_point_mutation(window, cx);
        self.restore_industrial_point_selection(ids.clone(), focused, window, cx);
        self.set_local_toast_message(format!("Updated {} point definitions", ids.len()), cx);
        Ok(())
    }

    pub(in crate::gui::views::app_view) fn set_selected_industrial_points_enabled(
        &mut self, enabled: bool, window: &mut Window, cx: &mut Context<Self>,
    ) {
        let scope = self.industrial_point_scope(cx);
        let ids = self.local_services.selected_industrial_points.clone();
        let patch = definitions::Patch { enabled: Some(enabled), ..Default::default() };
        if let Err(error) = self.apply_industrial_point_patch(&scope, &ids, &patch, window, cx) {
            self.set_local_error_message(error, cx);
        }
    }

    pub(in crate::gui::views::app_view) fn open_industrial_bulk_editor(
        &mut self, window: &mut Window, cx: &mut Context<Self>,
    ) {
        let scope = self.industrial_point_scope(cx);
        if let Err(error) = self.check_service_point_action_scope(&scope, cx) {
            self.set_local_error_message(error, cx); return;
        }
        let ids = self.local_services.selected_industrial_points.clone();
        if ids.is_empty() { self.set_local_error_message("Select points to edit", cx); return; }
        let parent = cx.entity();
        let hidden = self.industrial_hidden_selection(cx);
        let body = cx.new(|cx| BulkPointEditor {
            parent, scope, ids, hidden, change_enabled: false, enabled: true, change_device: false,
            device: cx.new(|cx| InputState::new(window, cx).localized_placeholder("Device / unit", window, cx)),
            change_simulation: false, simulation: SimulationEditor::new(None, window, cx),
            error: None,
        });
        self.open_deferred_dialog(cx, move |dialog, window, _| {
            let layout = ui_layout::DialogLayout::new(window.viewport_size(), px(560.));
            layout.frame(dialog).title(tr("Edit selected point definitions"))
                .child(layout.scrolling_form(px(480.)).child(body.clone()))
        });
    }

    pub(super) fn finish_industrial_point_mutation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mode = self.local_services.active_industrial_kind;
        self.local_services.selected_industrial_points.clear();
        self.local_services.selected_industrial_point = None;
        self.clear_industrial_simulator_point_editor(window, cx);
        self.sync_industrial_simulator_table(cx);
        self.local_services.industrial_points_table.update(cx, |table, cx| table.clear_selection(cx));
        self.store_industrial_profile_editor(mode, cx);
        self.schedule_gui_session_save(cx);
        cx.notify();
    }
}

struct BulkPointEditor {
    parent: Entity<RustmanAppView>,
    scope: PointMutationScope,
    ids: HashSet<String>,
    hidden: usize,
    change_enabled: bool,
    enabled: bool,
    change_device: bool,
    device: Entity<InputState>,
    change_simulation: bool,
    simulation: SimulationEditor,
    error: Option<String>,
}

impl Render for BulkPointEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        use gpui_kit::component::{checkbox::Checkbox, input::Input, Disableable, WindowExt};
        let capabilities = SimulationCapabilities::for_protocol(&self.scope.profile.protocol);
        let mut policies = self.scope.profile.points.iter().filter(|p| self.ids.contains(&p.id))
            .map(|p| rustman_iot_application::simulation::editor::RulePolicy::for_point(&self.scope.profile.protocol, &p.data_type, p.writable));
        if let Some(mut policy) = policies.next() {
            for next in policies { policy.intersect(&next); }
            self.simulation.configure(policy, window, cx);
        }
        v_flex().w_full().gap_3()
            .child(Label::new(format!("{} selected points ({} hidden by filters). Only checked fields will change.", self.ids.len(), self.hidden)).whitespace_normal())
            .child(Checkbox::new("bulk-change-enabled").label(tr("Change enabled state")).checked(self.change_enabled)
                .on_click(cx.listener(|this, checked, _, cx| { this.change_enabled = *checked; cx.notify(); })))
            .child(Checkbox::new("bulk-enabled").label(tr("Enabled")).checked(self.enabled).disabled(!self.change_enabled)
                .on_click(cx.listener(|this, checked, _, cx| { this.enabled = *checked; cx.notify(); })))
            .child(Checkbox::new("bulk-change-device").label(tr("Change device / unit")).checked(self.change_device)
                .on_click(cx.listener(|this, checked, _, cx| { this.change_device = *checked; cx.notify(); })))
            .child(Input::new(&self.device).disabled(!self.change_device))
            .child(Checkbox::new("bulk-change-simulation").label(tr("Replace generation rules")).checked(self.change_simulation)
                .on_click(cx.listener(|this, checked, _, cx| { this.change_simulation = *checked; cx.notify(); })))
            .when(self.change_simulation, |form| {
                let names = self.scope.profile.points.iter().filter(|p| self.ids.contains(&p.id))
                    .take(6).map(|p| definition_exchange::preview_text(&p.name)).collect::<Vec<_>>().join(", ");
                let form = form.child(Label::new(format!("Replace existing rules on {} points: {}{}. Seed values and addresses stay unchanged; no live service is started.",
                    self.ids.len(), names, if self.ids.len() > 6 { ", ..." } else { "" })).whitespace_normal());
                if let Some(caps) = &capabilities {
                    form.child(Label::new(format!("Minimum interval: {} ms. Every selected type must support the rule; invalid batches make no changes.", caps.minimum_interval_ms)).whitespace_normal())
                        .child(self.simulation.render_rule_fields(false, cx))
                } else {
                    form.child(Label::new("Only Static is available for this protocol. Dynamic generation has not been qualified.").whitespace_normal())
                }
            })
            .when_some(self.error.clone(), |form, error| form.child(Label::new(error).whitespace_normal().text_color(cx.theme().danger)))
            .child(h_flex().justify_end().gap_2()
                .child(Button::new("bulk-point-cancel").label(tr("Cancel")).on_click(|_, window, cx| window.close_dialog(cx)))
                .child(Button::new("bulk-point-apply").label(tr("Apply edits")).primary()
                    .disabled(!self.change_enabled && !self.change_device && !self.change_simulation)
                    .on_click(cx.listener(|this, _, window, cx| {
                        let simulation = if this.change_simulation {
                            let rule = if SimulationCapabilities::for_protocol(&this.scope.profile.protocol).is_some() {
                                this.simulation.candidate_rule(cx)
                            } else { Ok(SimulationRule::Static) };
                            match rule { Ok(rule) => Some(rule), Err(error) => { this.error = Some(error); cx.notify(); return; } }
                        } else { None };
                        let patch = definitions::Patch {
                            enabled: this.change_enabled.then_some(this.enabled),
                            device_id: this.change_device.then(|| this.device.read(cx).value().trim().to_string()),
                            simulation,
                        };
                        let result = this.parent.update(cx, |parent, cx| {
                            parent.apply_industrial_point_patch(&this.scope, &this.ids, &patch, window, cx)
                        });
                        match result {
                            Ok(()) => window.close_dialog(cx),
                            Err(error) => { this.error = Some(error); cx.notify(); }
                        }
                    }))))
    }
}
