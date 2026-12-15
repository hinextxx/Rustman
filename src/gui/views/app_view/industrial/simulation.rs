use super::super::industrial_actions::industrial_value_text;
use super::*;
use gpui_kit::component::{
    input::InputState,
    select::{SelectEvent, SelectState, SelectItem},
    searchable_list::{SearchableListChange, SearchableListDelegate},
};
use rustman_iot_api::simulation::{
    SimulationAction, SimulationControl, SimulationPhase, SimulationRule, SimulationSnapshot,
};
use std::collections::BTreeMap;
use rustman_iot_application::simulation::editor::{RulePolicy, MODES};

#[derive(Clone)]
struct RuleChoice { label: &'static str, disabled: bool }
impl SelectItem for RuleChoice {
    type Value = &'static str;
    fn title(&self) -> SharedString {
        if self.disabled { format!("{} (unavailable)", self.label).into() } else { self.label.into() }
    }
    fn value(&self) -> &Self::Value { &self.label }
    fn disabled(&self) -> bool { self.disabled }
}

struct RuleChoices(Vec<RuleChoice>);
impl SearchableListDelegate for RuleChoices {
    type Item = RuleChoice;
    fn items_count(&self, _: usize) -> usize { self.0.len() }
    fn item(&self, ix: IndexPath) -> Option<&Self::Item> { self.0.get(ix.row) }
    fn position<V>(&self, value: &V) -> Option<IndexPath>
    where Self::Item: SelectItem<Value = V>, V: PartialEq {
        self.0.position(value)
    }
    fn on_will_change(&mut self, selection: &mut Vec<(IndexPath, Self::Item)>, changes: &[SearchableListChange]) {
        // GPUI Kit's disabled item styling does not veto selection; use its public admission hook.
        if changes.iter().any(|change| matches!(change, SearchableListChange::Select { index }
            if self.item(*index).is_none_or(|item| item.disabled))) { return; }
        self.0.on_will_change(selection, changes);
    }
}

pub(in crate::gui::views::app_view) struct SimulationEditor {
    mode: Entity<SelectState<RuleChoices>>,
    boundary: Entity<SelectState<RuleChoices>>,
    fields: BTreeMap<&'static str, Entity<InputState>>,
    _subscriptions: Vec<gpui_kit::Subscription>,
    pub snapshot: Option<SimulationSnapshot>,
    pub pending: bool,
    pub unavailable: Option<(String, bool)>,
    pub refreshing: bool,
    pub visible: bool,
    policy: Option<RulePolicy>,
}

impl SimulationEditor {
    pub fn new<V: 'static>(
        rule: Option<&SimulationRule>,
        window: &mut Window,
        cx: &mut Context<V>,
    ) -> Self {
        let mode = cx.new(|cx| {
            SelectState::new(
                RuleChoices(MODES.iter().map(|label| RuleChoice { label, disabled: false }).collect()),
                Some(IndexPath::default().row(0)),
                window,
                cx,
            )
        });
        let boundary = cx.new(|cx| {
            SelectState::new(
                RuleChoices(["Hold", "Wrap"].into_iter().map(|label| RuleChoice { label, disabled: false }).collect()),
                Some(IndexPath::default().row(0)),
                window,
                cx,
            )
        });
        let fields = [
            ("interval", "1000"),
            ("step", "1"),
            ("min", "0"),
            ("max", "100"),
            ("sequence", "0, 1"),
            ("live", ""),
        ]
        .into_iter()
        .map(|(key, value)| {
            (
                key,
                cx.new(|cx| InputState::new(window, cx).default_value(value)),
            )
        })
        .collect();
        let subscription = cx.subscribe(
            &mode,
            |_, _, _: &SelectEvent<RuleChoices>, cx| cx.notify(),
        );
        let boundary_subscription = cx.subscribe(
            &boundary,
            |_, _, _: &SelectEvent<RuleChoices>, cx| cx.notify(),
        );
        let mut this = Self {
            mode,
            boundary,
            fields,
            _subscriptions: vec![subscription, boundary_subscription],
            snapshot: None,
            pending: false,
            unavailable: None,
            refreshing: false,
            visible: false,
            policy: None,
        };
        for input in this.fields.values() {
            this._subscriptions.push(cx.subscribe(input, |_, _, _: &gpui_kit::component::input::InputEvent, cx| cx.notify()));
        }
        this.load_rule(rule.unwrap_or(&SimulationRule::Static), window, cx);
        this
    }

    pub fn configure(&mut self, policy: RulePolicy, window: &mut Window, cx: &mut gpui_kit::App) {
        if self.policy.as_ref() == Some(&policy) { return; }
        // Keep selection and draft fields intact when their policy becomes invalid.
        self.mode.update(cx, |state, cx| {
            let selected = state.selected_value().copied().unwrap_or("Static");
            state.set_items(RuleChoices(MODES.iter().enumerate()
                .map(|(i, label)| RuleChoice { label, disabled: !policy.modes[i] }).collect()), window, cx);
            // Replace the selected item's cached label without discarding an invalid draft.
            state.set_selected_value(&selected, window, cx);
        });
        self.boundary.update(cx, |state, cx| {
            let selected = state.selected_value().copied().unwrap_or("Hold");
            state.set_items(RuleChoices(["Hold", "Wrap"].into_iter()
                .map(|label| RuleChoice { label, disabled: label == "Wrap" && !policy.wrap }).collect()), window, cx);
            state.set_selected_value(&selected, window, cx);
        });
        self.policy = Some(policy);
    }

    pub fn load_rule(
        &mut self,
        rule: &SimulationRule,
        window: &mut Window,
        cx: &mut gpui_kit::App,
    ) {
        let mut values = BTreeMap::from([
            ("interval", "1000".into()),
            ("step", "1".into()),
            ("min", "0".into()),
            ("max", "100".into()),
            ("sequence", "0, 1".into()),
            ("live", String::new()),
        ]);
        let (mode, wrap) = match rule {
            SimulationRule::Static => (0, false),
            SimulationRule::Ramp {
                interval_ms,
                decreasing,
                step,
                minimum,
                maximum,
                wrap,
            } => {
                values.insert("interval", interval_ms.to_string());
                values.insert("step", step.clone());
                values.insert("min", minimum.clone());
                values.insert("max", maximum.clone());
                (if *decreasing { 2 } else { 1 }, *wrap)
            }
            SimulationRule::Toggle { interval_ms } => {
                values.insert("interval", interval_ms.to_string());
                (3, false)
            }
            SimulationRule::Sequence {
                interval_ms,
                values: sequence,
                repeat,
            } => {
                values.insert("interval", interval_ms.to_string());
                values.insert("sequence", sequence.join(", "));
                (if *repeat { 5 } else { 4 }, false)
            }
        };
        self.mode.update(cx, |s, cx| {
            s.set_selected_index(Some(IndexPath::default().row(mode)), window, cx)
        });
        self.boundary.update(cx, |s, cx| {
            s.set_selected_index(
                Some(IndexPath::default().row(usize::from(wrap))),
                window,
                cx,
            )
        });
        for (key, value) in values {
            self.fields[key].update(cx, |s, cx| s.set_value(value, window, cx));
        }
    }

    pub fn rule(
        &self, kind: &str, initial: &str, minimum_interval_ms: u64, cx: &gpui_kit::App,
    ) -> Result<SimulationRule, String> {
        let rule = self.candidate_rule(cx)?;
        let initial = super::super::industrial_actions::parse_simulator_point_value(kind, initial)?;
        rustman_iot_application::simulation::Generator::new(kind, initial, &rule, minimum_interval_ms)?;
        Ok(rule)
    }

    pub fn candidate_rule(&self, cx: &gpui_kit::App) -> Result<SimulationRule, String> {
        let mode = self.mode.read(cx).selected_value().and_then(|value| MODES.iter().position(|label| label == value)).unwrap_or(0);
        let get = |key| self.fields[key].read(cx).value().trim().to_string();
        let interval_ms = if mode == 0 {
            0
        } else {
            get("interval")
                .parse()
                .map_err(|_| "Interval must be an integer in milliseconds")?
        };
        let rule = match mode {
            1 | 2 => SimulationRule::Ramp {
                interval_ms,
                decreasing: mode == 2,
                step: get("step"),
                minimum: get("min"),
                maximum: get("max"),
                wrap: self
                    .boundary
                    .read(cx)
                    .selected_value()
                    .is_some_and(|value| *value == "Wrap"),
            },
            3 => SimulationRule::Toggle { interval_ms },
            4 | 5 => SimulationRule::Sequence {
                interval_ms,
                values: get("sequence")
                    .split(',')
                    .map(|s| s.trim().to_string())
                    .collect(),
                repeat: mode == 5,
            },
            _ => SimulationRule::Static,
        };
        if let Some(policy) = &self.policy { policy.validate(&rule)?; }
        Ok(rule)
    }
    pub fn render_rule_fields(&self, disabled: bool, cx: &gpui_kit::App) -> gpui_kit::Div {
        let mode = self.mode.read(cx).selected_value().and_then(|value| MODES.iter().position(|label| label == value)).unwrap_or(0);
        let mut form = v_flex().gap_2()
            .child(Select::new(&self.mode).w_full().disabled(disabled));
        if mode != 0 {
            let mut keys = vec![("interval", "Interval (ms)")];
            if mode == 1 || mode == 2 {
                keys.extend([("step", "Step"), ("min", "Minimum"), ("max", "Maximum")]);
            }
            if mode == 4 || mode == 5 { keys.push(("sequence", "Values (comma-separated)")); }
            let fields = keys.into_iter().map(|(key, label)| v_flex().flex_1().min_w(px(140.)).gap_1()
                .child(Label::new(label).id(format!("simulation-label-{key}")).text_xs().text_color(cx.theme().muted_foreground))
                .child(Input::new(&self.fields[key]).w_full().disabled(disabled)));
            form = form.child(h_flex().items_start().flex_wrap().gap_2().children(fields));
            if mode == 1 || mode == 2 {
                form = form.child(Select::new(&self.boundary).w_full().disabled(disabled));
            }
        }
        if let Some(policy) = &self.policy {
            form = form.child(Label::new(format!("Interval: {}..60000 ms. Unqualified modes are disabled.", policy.minimum_interval_ms))
                .whitespace_normal().text_xs().text_color(cx.theme().muted_foreground));
        }
        if let Err(error) = self.candidate_rule(cx) {
            form = form.child(Label::new(error).whitespace_normal().text_xs().text_color(cx.theme().danger));
        }
        form
    }

}

impl RustmanAppView {
    pub(in crate::gui::views::app_view) fn sync_simulation_rule_policy(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let kind = self.local_services.industrial_point_type_input.read(cx).value();
        let writable = self.local_services.industrial_point_access_select.read(cx).selected_value().copied() == Some("Read / Write");
        let policy = RulePolicy::for_point(self.local_services.active_industrial_kind.key(), kind.trim(), writable);
        self.local_services.simulation.configure(policy, window, cx);
    }

    pub(in crate::gui::views::app_view) fn accept_simulation_snapshot(
        &mut self,
        id: &str,
        snapshot: SimulationSnapshot,
        cx: &mut Context<Self>,
    ) {
        if self
            .industrial
            .simulator
            .as_ref()
            .is_none_or(|s| s.id != id)
        {
            return;
        }
        if self
            .local_services
            .simulation
            .snapshot
            .as_ref()
            .is_some_and(|old| {
                old.instance_id != snapshot.instance_id || old.revision > snapshot.revision
            })
        {
            return;
        }
        if self.local_services.active_industrial_kind.supports_simulation() {
            self.local_services
                .industrial_points_table
                .update(cx, |table, cx| {
                    table.delegate_mut().set_live(&snapshot);
                    // Value updates must preserve column sizing and scroll state.
                    cx.notify();
                });
        }
        self.local_services.simulation.unavailable = None;
        self.local_services.simulation.refreshing = false;
        self.local_services.simulation.snapshot = Some(snapshot);
        cx.notify();
    }
    pub(in crate::gui::views::app_view) fn sync_simulation_visibility(&mut self) {
        let visible = !self.workspaces.frozen
            && self.active_module == AppModule::IndustrialServices
            && self.local_services.active_industrial_kind.supports_simulation();
        if self.local_services.simulation.visible != visible
            && self
                .industrial
                .runtime
                .send(IndustrialCommand::WatchSimulation(visible))
                .is_ok()
        {
            self.local_services.simulation.visible = visible;
        }
    }

    fn selected_simulation_ids(&self) -> Vec<String> {
        let mut ids = self.local_services.selected_industrial_points.iter().cloned().collect::<Vec<_>>();
        ids.sort();
        ids
    }

    fn prepare_simulation_control(&self, ids: &[String], action: SimulationAction) -> Result<SimulationControl, String> {
        let definitions = self.local_services.industrial_points.get(&self.local_services.active_industrial_kind)
            .map_or(&[][..], Vec::as_slice);
        rustman_iot_application::simulation::control::prepare(
            self.local_services.simulation.snapshot.as_ref(), definitions, ids, action)
    }

    fn control_selected_simulation(&mut self, action: SimulationAction, cx: &mut Context<Self>) {
        let ids = self.selected_simulation_ids();
        self.control_simulation_points(&ids, action, cx);
    }

    fn control_simulation_points(&mut self, ids: &[String], action: SimulationAction, cx: &mut Context<Self>) {
        if self.industrial.service_pending || self.local_services.simulation.pending {
            self.set_local_error_message("Wait for the pending simulation action", cx);
            return;
        }
        let control = match self.prepare_simulation_control(ids, action) {
            Ok(control) => control,
            Err(error) => { self.set_local_error_message(error, cx); return; }
        };
        let Some(service) = &self.industrial.simulator else {
            self.set_local_error_message("Start the service before controlling live values", cx);
            return;
        };
        match self
            .industrial
            .runtime
            .send(IndustrialCommand::ControlSimulation {
                simulator_id: service.id.clone(),
                control,
            }) {
            Ok(()) => self.local_services.simulation.pending = true,
            Err(error) => self.set_local_error_message(error, cx),
        }
        cx.notify();
    }

    pub(in crate::gui::views::app_view) fn render_simulation_controls(
        &self,
        running: bool,
        selected: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let editor = &self.local_services.simulation;
        let selected_ids = self.selected_simulation_ids();
        let id = self.local_services.selected_industrial_point.and_then(|index| self.local_services.industrial_points.get(&self.local_services.active_industrial_kind).and_then(|points| points.get(index)).map(|p| p.id.clone()));
        let live = editor
            .snapshot
            .as_ref()
            .and_then(|s| s.points.iter().find(|p| Some(&p.point_id) == id.as_ref()));
        let unavailable = !running
            || self.industrial.service_pending
            || editor.pending
            || editor.snapshot.as_ref().is_none_or(|s| s.requires_restart);
        let phase = live.map(|p| p.phase);
        let manual_unavailable = unavailable || !matches!(phase,
            Some(SimulationPhase::Ready | SimulationPhase::Paused | SimulationPhase::Completed));
        let controls = [
            ("Start", SimulationAction::Start), ("Pause", SimulationAction::Pause),
            ("Resume", SimulationAction::Resume), ("Reset", SimulationAction::Reset),
        ].into_iter().map(|(label, action)| {
            let error = self.prepare_simulation_control(&selected_ids, action.clone()).err();
            Button::new(SharedString::from(format!("point-simulation-{label}"))).small().label(label)
                .disabled(unavailable || error.is_some())
                .tooltip(error.unwrap_or_else(|| format!("{label}: all {} checked points, including hidden rows. Live updates report per-point outcomes.", selected_ids.len())))
                .on_click(cx.listener(move |this, _, _, cx| this.control_selected_simulation(action.clone(), cx)))
        });
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |time| u64::try_from(time.as_millis()).unwrap_or(u64::MAX));
        let mut form = v_flex().gap_2()
            .child(self.render_box_title(cx, "Value generation"))
            .child(editor.render_rule_fields(running || !selected, cx));
        if self.local_services.active_industrial_kind == IndustrialMode::Dlt645 {
            form = form.child(Label::new("Energy: Ramp up with Hold, 500..60000 ms, 0.01 kWh precision. Byte identifiers are Static only.")
                .whitespace_normal().text_xs().text_color(cx.theme().muted_foreground));
        }
        if running {
            form = form.child(self.render_box_title(cx, "Live simulation"))
                .when_some(editor.unavailable.as_ref(), |form, (message, retryable)| form
                    .child(Label::new(message.clone()).whitespace_normal().text_xs())
                    .when(*retryable, |form| form.child(Button::new("simulation-refresh").small().label(tr("Retry snapshot"))
                        .disabled(editor.refreshing).tooltip("One read-only attempt; never replays writes or restarts generation")
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(service) = &this.industrial.simulator {
                                match this.industrial.runtime.send(IndustrialCommand::RefreshSimulation { simulator_id: service.id.clone() }) {
                                    Ok(()) => this.local_services.simulation.refreshing = true,
                                    Err(error) => this.set_local_error_message(error, cx),
                                }
                                cx.notify();
                            }
                        })))))
                .when(editor.snapshot.as_ref().is_some_and(|s| s.requires_restart), |form| form.child(
                    Label::new("Update outcome unknown: stop and restart the service before further controls. No command is replayed.")
                        .whitespace_normal().text_xs().text_color(cx.theme().danger)))
                .when(self.local_services.active_industrial_kind == IndustrialMode::Bacnet, |form| form.child(
                    Label::new("Generated values use priority 16. Readback is polling-only; generated COV is not qualified.")
                        .whitespace_normal().text_xs().text_color(cx.theme().muted_foreground)))
                .child(h_flex().gap_1().flex_wrap().children([
                    Button::new("simulation-select-current").small().label(if id.as_ref().is_some_and(|id| selected_ids.contains(id)) { "Remove current" } else { "Add current" }).on_click(cx.listener(|this, _, _, cx| this.toggle_industrial_simulator_point_selection(cx))),
                    Button::new("simulation-select-all").small().label(tr("Select dynamic")).tooltip(tr("Select enabled points with generation rules")).on_click(cx.listener(|this, _, _, cx| this.select_all_industrial_simulator_points(cx))),
                    Button::new("simulation-clear-selection").small().label(tr("Clear")).on_click(cx.listener(|this, _, _, cx| this.clear_industrial_simulator_point_selection(cx))),
                ]))
                .child(div().text_xs().text_color(cx.theme().muted_foreground).child(format!("{} checked points ({} hidden). Group controls apply to all checked points.", selected_ids.len(), self.industrial_hidden_selection(cx))))
                .child(div().text_xs().child(live.map_or_else(|| if editor.unavailable.is_some() { "Generation controls unavailable".into() } else { "Waiting for service snapshot".into() }, |p| format!("{:?} / skipped {}", p.phase, p.skipped))))
                .child(div().text_xs().child(live.and_then(|p| p.observed.as_ref()).map_or_else(|| "Observed: unavailable".into(), |v| format!("Observed: {}", industrial_value_text(v)))))
                .child(div().text_xs().child(live.and_then(|p| p.last_applied.as_ref()).map_or_else(|| "Last applied: none".into(), |v| format!("Last applied: {}", industrial_value_text(v)))))
                .child(div().text_xs().child(live.and_then(|p| p.update_outcome).map_or_else(|| "Outcome: none".into(), |outcome| format!("Outcome: {outcome:?}"))))
                .child(div().text_xs().child(live.and_then(|p| p.observation_age_ms(now)).map_or_else(|| "Observation age: unavailable".into(), |age| format!("Observation age: {age} ms"))))
                .when_some(live.and_then(|p| p.observed_native.as_ref()), |this, native| this
                    .child(div().text_xs().child(format!("Quality: {}", native.quality.as_deref().unwrap_or("unavailable"))))
                    .child(div().text_xs().child(format!("Source time (Unix ms): {}", native.source_unix_ms.map_or_else(|| "unavailable".into(), |time| time.to_string())))))
                .child(h_flex().gap_1().flex_wrap().children(controls))
                .child(self.render_industrial_simulator_input(cx, "Focused point live value", &editor.fields["live"], manual_unavailable))
                .child(Button::new("simulation-set-value").small().label(tr("Set focused value")).disabled(manual_unavailable)
                    .tooltip("Update only the focused point, independently of checked rows. Pause it before writing.")
                    .on_click(cx.listener(|this, _, _, cx| {
                        let point = this.local_services.selected_industrial_point.and_then(|index|
                            this.local_services.industrial_points.get(&this.local_services.active_industrial_kind)
                                .and_then(|points| points.get(index))).cloned();
                        let Some(point) = point else { this.set_local_error_message("Focus a point before setting its value", cx); return; };
                        let value = this.local_services.simulation.fields["live"].read(cx).value().to_string();
                        match super::super::industrial_actions::parse_simulator_point_value(&point.data_type, &value) {
                            Ok(value) => this.control_simulation_points(&[point.id], SimulationAction::SetValue { value }, cx),
                            Err(error) => this.set_local_error_message(error, cx),
                        }
                    })))
                .child(div().text_xs().text_color(cx.theme().muted_foreground).child("Client/manual writes may be overwritten by the next generated value. Definitions remain unchanged."));
            if let Some(error) = live.and_then(|p| p.error.as_ref()) {
                form = form.child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().danger)
                        .child(error.clone()),
                );
            }
        }
        form
    }
}
