//! Named service definitions are separate from one-off editor recovery and running instances.
use super::*;
use gpui_kit::base::StyledExt as _;
use gpui_kit::component::{
    Disableable, WindowExt as _,
    dialog::DialogFooter,
    input::{Input, InputEvent},
    select::{Select, SelectEvent},
};
use rustman_application::{
    domain::{ServiceProfileId, WorkspaceId},
    simulators::profiles::{self, SavedServiceProfile, SavedServiceProfiles},
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    SaveNew,
    Copy,
    Replace,
    Delete,
    Load,
}
pub(in crate::gui::views::app_view) struct ProfileManager {
    workspace: (WorkspaceId, std::path::PathBuf),
    original: SimulatorProfile,
    selected: Entity<SelectState<SearchableVec<String>>>,
    name: Entity<InputState>,
    baseline: Option<SavedServiceProfiles>,
    operation: uuid::Uuid,
    preferred: Option<ServiceProfileId>,
    busy: bool,
    confirmation: Option<(Action, ServiceProfileId)>,
    status: String,
}
impl ProfileManager {
    fn selected(&self, cx: &App) -> Option<&SavedServiceProfile> {
        let name = self.selected.read(cx).selected_value()?;
        self.baseline
            .as_ref()?
            .entries
            .iter()
            .find(|entry| &entry.profile.name == name)
    }
}
impl RustmanAppView {
    fn service_profile_editor_valid(&self, data: &ProfileManager, cx: &App) -> bool {
        !self.workspaces.frozen
            && !self.workspaces.recovery
            && !self.shutdown_pending
            && !self.command_admission_blocked
            && self.workspaces.identity().as_ref() == Some(&data.workspace)
            && !self.local_services.pending.contains(&data.original.kind)
            && !self
                .local_services
                .instances
                .contains_key(&data.original.kind)
            && self
                .local_service_profile(data.original.kind, cx)
                .is_ok_and(|current| current == data.original)
    }
    pub(super) fn open_service_profiles(
        &mut self,
        kind: SimulatorKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(workspace) = self.workspaces.identity() else {
            return;
        };
        if self.local_services.instances.contains_key(&kind)
            || self.local_services.pending.contains(&kind)
        {
            return;
        }
        if kind == SimulatorKind::Http
            && self.local_services.selected_http_route.is_some()
            && !self.apply_http_route_editor(cx)
        {
            return;
        }
        let original = match self.local_service_profile(kind, cx) {
            Ok(profile) => profile,
            Err(error) => {
                self.set_service_action_error(
                    kind,
                    format!(
                        "Fix the current service configuration before opening profiles: {error}"
                    ),
                    cx,
                );
                return;
            }
        };
        let selected = cx.new(|cx| {
            SelectState::new(SearchableVec::new(Vec::<String>::new()), None, window, cx)
                .searchable(true)
        });
        let name = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(original.name.clone())
                .localized_placeholder("Distinct profile name", window, cx)
        });
        let state = cx.new(|_| ProfileManager {
            workspace,
            original,
            selected: selected.clone(),
            name: name.clone(),
            baseline: None,
            operation: uuid::Uuid::new_v4(),
            preferred: None,
            busy: false,
            confirmation: None,
            status: "Loading saved profiles...".into(),
        });
        self.service_profiles = Some(state.downgrade());
        let weak = state.downgrade();
        cx.subscribe(
            &selected,
            move |_, _, _: &SelectEvent<SearchableVec<String>>, cx| {
                let _ = weak.update(cx, |state, cx| {
                    state.confirmation = None;
                    cx.notify();
                });
                cx.notify();
            },
        )
        .detach();
        let weak = state.downgrade();
        cx.subscribe(&name, move |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                let _ = weak.update(cx, |state, cx| {
                    state.confirmation = None;
                    cx.notify();
                });
                cx.notify();
            }
        })
        .detach();
        self.service_profile_command(&state, None, None, cx);
        let owner = cx.entity();
        self.open_deferred_dialog(cx, move |dialog, window, cx| {
            let layout = ui_layout::DialogLayout::new(window.viewport_size(), px(760.));
            let data = state.read(cx);
            let valid = owner.read(cx).service_profile_editor_valid(data, cx);
            let disabled = data.busy || !valid;
            let selected = data.selected(cx);
            let mut body = layout.content().gap_2()
                .child(Label::new(format!("{} / {}", data.original.kind.label(), data.original.name)).font_semibold())
                .child(Label::new("Named saved definitions are separate from the current editor's recovery state. No action starts a listener, changes another protocol, or copies client configuration. Stop before applying a saved definition.").text_sm().whitespace_normal())
                .child(Label::new("Private plaintext, including test credentials and file paths, is included in workspace archives. Limits: 16 profiles per protocol; 2 MiB encoded each / 3 MiB total. Referenced certificate/key files are not embedded.").text_xs().whitespace_normal())
                .child(Label::new(tr("Saved profile")).text_sm())
                .child(Select::new(&data.selected).w_full().disabled(disabled))
                .child(Label::new(selected.map_or_else(|| "No profile selected".into(), |entry| format!("Configured bind: {} | Network exposure: {} | Saved identity: {}", entry.profile.bind, entry.profile.allow_non_loopback, entry.id))).text_sm().whitespace_normal())
                .child(Label::new(tr("Name for Save new / Copy / Replace")).text_sm())
                .child(Input::new(&data.name).w_full().disabled(disabled));
            let mut actions = h_flex().gap_2().flex_wrap();
            for (id, label, action) in [
                ("new", "Save current as new", Action::SaveNew),
                ("copy", "Copy selected as new", Action::Copy),
                ("replace", "Replace selected with current", Action::Replace),
                ("delete", "Delete selected", Action::Delete),
                ("load", "Load selected into editor", Action::Load),
            ] {
                let owner = owner.clone(); let state = state.clone();
                actions = actions.child(Button::new(format!("service-profile-{id}")).label(label)
                    .disabled(disabled || data.baseline.is_none() || (action != Action::SaveNew && selected.is_none()))
                    .on_click(move |_, window, cx| owner.update(cx, |owner, cx| owner.service_profile_action(&state, action, window, cx))));
            }
            body = body.child(actions).child(Label::new(if valid { data.status.clone() } else { "Editor, workspace or runtime changed. Close and reopen this manager; no saved profile is automatically applied.".into() }).text_sm().whitespace_normal());
            let reload_owner=owner.clone(); let reload_state=state.clone();
            layout.frame(dialog).title(tr("Network service profiles")).overlay_closable(false).keyboard(false).close_button(false)
                .child(layout.scrolling_form(px(390.)).child(body))
                .footer(DialogFooter::new()
                    .child(Button::new("service-profile-reload").label(tr("Reload saved list")).disabled(disabled)
                        .on_click(move |_, _, cx| reload_owner.update(cx, |owner,cx| owner.service_profile_command(&reload_state,None,None,cx))))
                    .child(Button::new("service-profile-close").label(tr("Close")).disabled(data.busy)
                        .on_click(|_, window, cx| window.close_dialog(cx))))
        });
    }
    fn service_profile_command(
        &mut self,
        state: &Entity<ProfileManager>,
        replacement: Option<SavedServiceProfiles>,
        preferred: Option<ServiceProfileId>,
        cx: &mut Context<Self>,
    ) {
        let data = state.read(cx);
        if data.busy || !self.service_profile_editor_valid(data, cx) {
            return;
        }
        if let Some(input) = &replacement {
            if let Err(error) = profiles::validate(data.original.kind, &input.entries) {
                state.update(cx, |state, cx| {
                    state.status = error.to_string();
                    cx.notify();
                });
                cx.notify();
                return;
            }
        }
        let operation = uuid::Uuid::new_v4();
        let saving = replacement.is_some();
        if self.queue_gui_intent(
            GuiIntent::ServiceProfiles {
                operation,
                workspace: data.workspace.0,
                kind: data.original.kind,
                replacement,
            },
            cx,
        ) {
            state.update(cx, |state, cx| {
                state.operation = operation;
                state.preferred = preferred;
                state.busy = true;
                state.confirmation = None;
                state.status = if saving {
                    "Saving the reviewed profile library..."
                } else {
                    "Loading current profiles..."
                }
                .into();
                cx.notify();
            });
        } else {
            state.update(cx, |state, cx| {
                state.status =
                    "Storage command not accepted; nothing changed. Retry explicitly.".into();
                cx.notify();
            });
        }
        cx.notify();
    }
    fn service_profile_action(
        &mut self,
        state: &Entity<ProfileManager>,
        action: Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let data = state.read(cx);
        if data.busy || !self.service_profile_editor_valid(data, cx) {
            return;
        }
        let Some(mut input) = data.baseline.clone() else {
            return;
        };
        let selected = data.selected(cx).cloned();
        if matches!(action, Action::Replace | Action::Delete | Action::Load) {
            let Some(selected) = &selected else {
                return;
            };
            if data.confirmation != Some((action, selected.id)) {
                let id = selected.id;
                state.update(cx,|state,cx| {
                    state.confirmation=Some((action,id));
                    state.status=match action {
                        Action::Delete => "Click Delete selected again to remove this named definition. Current editor and running services are unchanged.",
                        Action::Load => "Click Load selected again to replace all current editor settings, including routes, test credentials and network-exposure preference. Nothing starts; this does not copy anything into a client.",
                        _ => "Click Replace selected again to overwrite that named definition with the captured current editor and entered name. No other profile changes.",
                    }.into(); cx.notify();
                });
                cx.notify();
                return;
            }
        }
        let preferred = match action {
            Action::SaveNew | Action::Copy => {
                let mut profile = if action == Action::SaveNew {
                    data.original.clone()
                } else {
                    let Some(selected) = selected else {
                        return;
                    };
                    selected.profile
                };
                profile.name = data.name.read(cx).value().to_string();
                let id = ServiceProfileId::new();
                input.entries.push(SavedServiceProfile { id, profile });
                Some(id)
            }
            Action::Replace => {
                let Some(selected) = selected else {
                    return;
                };
                let Some(entry) = input
                    .entries
                    .iter_mut()
                    .find(|entry| entry.id == selected.id)
                else {
                    return;
                };
                entry.profile = data.original.clone();
                entry.profile.name = data.name.read(cx).value().to_string();
                Some(entry.id)
            }
            Action::Delete => {
                let Some(selected) = selected else {
                    return;
                };
                input.entries.retain(|entry| entry.id != selected.id);
                None
            }
            Action::Load => {
                let Some(selected) = selected else {
                    return;
                };
                match self.load_service_profile_into_editor(&selected.profile, window, cx) {
                    Ok(()) => {
                        window.close_dialog(cx);
                        self.set_local_toast_message(
                            "Saved service profile loaded into the editor; nothing started",
                            cx,
                        );
                    }
                    Err(error) => {
                        state.update(cx, |state, cx| {
                            state.status = error;
                            cx.notify();
                        });
                        cx.notify();
                    }
                }
                return;
            }
        };
        self.service_profile_command(state, Some(input), preferred, cx);
    }
    fn load_service_profile_into_editor(
        &mut self,
        profile: &SimulatorProfile,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        profile.validate().map_err(|error| error.user_message())?;
        let fields = configuration::fields_from_profile(profile)?;
        let kind = profile.kind;
        let mut restored = configuration::config_from_fields(kind, &fields)?;
        if let (SimulatorConfig::Http(source), SimulatorConfig::Http(target)) =
            (&profile.config, &mut restored)
        {
            target.routes = source.routes.clone();
        }
        if restored != profile.config {
            return Err("This editor cannot represent every saved setting. Nothing was applied; the saved definition is unchanged.".into());
        }
        for (input, value) in [
            (
                &self.local_services.profile_name_inputs[&kind],
                profile.name.clone(),
            ),
            (
                &self.local_services.profile_bind_inputs[&kind],
                profile.bind.to_string(),
            ),
            (
                &self.local_services.profile_scenario_inputs[&kind],
                profile.scenario.clone(),
            ),
            (
                &self.local_services.profile_seed_inputs[&kind],
                profile.seed.to_string(),
            ),
        ] {
            input.update(cx, |input, cx| input.set_value(value, window, cx));
        }
        for (key, value) in fields {
            self.local_services.config_inputs[&kind][&key]
                .update(cx, |input, cx| input.set_value(value, window, cx));
        }
        self.local_services
            .allow_non_loopback
            .insert(kind, profile.allow_non_loopback);
        if let SimulatorConfig::Http(config) = &profile.config {
            self.local_services.http_routes = config.routes.clone();
            self.local_services.selected_http_route = None;
            if !config.routes.is_empty() {
                self.select_http_route(0, window, cx);
            }
        }
        self.local_services.action_errors.remove(&kind);
        self.schedule_gui_session_save(cx);
        cx.notify();
        Ok(())
    }
    pub(in crate::gui::views::app_view) fn apply_service_profiles(
        &mut self,
        operation: uuid::Uuid,
        result: Result<SavedServiceProfiles, String>,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = self.service_profiles.as_ref().and_then(WeakEntity::upgrade) else {
            return;
        };
        if state.read(cx).operation != operation
            || self.workspaces.identity().as_ref() != Some(&state.read(cx).workspace)
        {
            return;
        }
        let _=cx.update_window(self.window_handle,|_,window,cx| state.update(cx,|state,cx| {
            state.busy=false; state.confirmation=None;
            match result {
                Ok(input) => {
                    let preferred=state.preferred.or_else(||state.selected(cx).map(|entry|entry.id));
                    state.selected.update(cx,|select,cx| {
                        select.set_items(SearchableVec::new(input.entries.iter().map(|entry|entry.profile.name.clone()).collect::<Vec<_>>()),window,cx);
                        select.set_selected_index(None,window,cx);
                        if let Some(entry)=input.entries.iter().find(|entry|Some(entry.id)==preferred) { select.set_selected_value(&entry.profile.name,window,cx); }
                    });
                    state.baseline=Some(input); state.status="Current saved list loaded. Editor unchanged; nothing started.".into();
                }
                Err(error) => { state.baseline=None; state.status=format!("{error}. Current editor retained. Reload to reconcile before another save; no automatic retry."); }
            }
            cx.notify();
        }));
        cx.notify();
    }
}
