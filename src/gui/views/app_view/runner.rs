use super::*;
mod fixtures;
mod profiles;
mod rule_editor;
mod rules;
mod runtime_inputs;
mod scenarios;
mod scenario_results;
mod workspace;
use workspace::RunnerPane;
use crate::gui::runner::{RunKind, RunnerUpdate};
use gpui_kit::component::Disableable;
use gpui_kit::component::WindowExt;
use gpui_kit::component::{
    checkbox::Checkbox,
    input::Input,
    label::Label,
    select::{Select, SelectItem},
    table::{Column, DataTable, TableDelegate, TableEvent},
};
use profiles::ProfileChoice;
use rustman_application::{
    domain::RunProfileId,
    runner::{profiles::ProfileSet, RunProfile},
};
use rustman_application::{
    domain::{EnvironmentId, ExecutionId},
    runner::{RunCatalog, RunOptions, RunProgress, RunReport, StepResult, StepStatus},
};

#[derive(Clone)]
struct EnvironmentChoice {
    id: Option<EnvironmentId>,
    name: String,
}
impl SelectItem for EnvironmentChoice {
    type Value = Option<EnvironmentId>;
    fn title(&self) -> SharedString {
        self.name.clone().into()
    }
    fn value(&self) -> &Self::Value {
        &self.id
    }
}

pub(super) struct RunnerViewState {
    pane: RunnerPane,
    scenario_editor: Option<Entity<scenarios::ScenarioEditor>>,
    pub active: bool,
    _input_subscriptions: Vec<Subscription>,
    pub running: Option<ExecutionId>,
    catalog: RunCatalog,
    fixtures: Vec<rustman_application::domain::runner::WorkflowFixture>,
    rules: Vec<rustman_application::domain::runner_rules::RequestRules>,
    profiles: ProfileSet,
    loaded_profile: Option<RunProfileId>,
    profile_selection: Entity<SelectState<Vec<ProfileChoice>>>,
    profile_name: Entity<InputState>,
    selected: HashSet<String>,
    iterations: Entity<InputState>,
    delay: Entity<InputState>,
    timeout: Entity<InputState>,
    environment: Entity<SelectState<Vec<EnvironmentChoice>>>,
    stop_on_failure: bool,
    progress: Option<RunProgress>,
    report: Option<RunReport>,
    displayed_kind: RunKind,
    scenario_steps: Vec<rustman_application::runner::scenario::ScenarioStepIdentity>,
    scenario_diagnostics: Vec<rustman_application::runner::diagnostics::StepDiagnostic>,
    scenario_cleanup: Vec<rustman_application::runner::scenario::scopes::ScopeCleanup>,
    table: Entity<TableState<RunnerTable>>,
    filter: usize,
    detail: String,
}

struct RunnerTable {
    rows: Vec<StepResult>,
    diagnostics: Vec<Option<rustman_application::runner::diagnostics::StepDiagnostic>>,
    step_ids: Vec<Option<rustman_application::domain::StepId>>,
    columns: Vec<Column>,
}
impl RunnerTable {
    fn new() -> Self {
        Self {
            rows: Vec::new(),
            diagnostics: Vec::new(),
            step_ids: Vec::new(),
            columns: [
                ("iteration", "Row / Iteration", 112.),
                ("name", "Request", 200.),
                ("status", "Result", 104.),
                ("protocol_status", "Protocol / Code", 130.),
                ("time", "Time (ms)", 94.),
                ("tests", "Tests P/F", 96.),
                ("step", "Scenario step ID", 285.),
                ("failure", "Failure stage", 140.),
            ]
            .into_iter()
            .map(|(id, title, width)| {
                Column::new(id, title)
                    .width(px(width))
                    .resizable(true)
                    .movable(false)
            })
            .collect(),
        }
    }
}
impl TableDelegate for RunnerTable {
    fn columns_count(&self, _: &App) -> usize {
        self.columns.len()
    }
    fn rows_count(&self, _: &App) -> usize {
        self.rows.len()
    }
    fn column(&self, i: usize, _: &App) -> Column {
        self.columns[i].clone()
    }
    fn render_td(
        &mut self,
        row: usize,
        col: usize,
        _: &mut Window,
        _: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let r = &self.rows[row];
        Label::new(match col {
            0 => r.dataset_row.map_or_else(
                || r.iteration.to_string(),
                |row| format!("{row} / {}", r.iteration),
            ),
            1 => r.name.clone(),
            2 => format!("{:?}", r.status),
            3 => format!(
                "{} / {}",
                r.protocol.label(),
                r.grpc_status
                    .map(|c| c.to_string())
                    .or_else(|| r.http_status.map(|c| c.to_string()))
                    .unwrap_or_else(|| "--".into())
            ),
            4 => r.elapsed_ms.to_string(),
            5 => format!("{} / {}", r.passed_tests, r.failed_tests),
            6 => self.step_ids.get(row).copied().flatten().map_or_else(||"--".into(),|id|id.to_string()),
            _ => self.diagnostics.get(row).and_then(|d| d.as_ref()).map_or_else(|| "Unavailable".into(), |d| format!("{:?}", d.failure)),
        })
        .text_sm()
    }
}

impl RustmanAppView {
    pub(super) fn apply_runner_update(&mut self, update: RunnerUpdate, cx: &mut Context<Self>) {
        match update {
            RunnerUpdate::ScenarioReview(review) => self.show_scenario_review(review, cx),
            RunnerUpdate::ScenarioReports(reports) => self.show_scenario_reports(reports, cx),
            RunnerUpdate::Scenarios { profiles, selected, open } => self.apply_scenarios(profiles, selected, open, cx),
            RunnerUpdate::ScenarioInputsRequired { requirements, id, write_review } => self.prompt_scenario_inputs(requirements, id, write_review, cx),
            RunnerUpdate::ScenarioFinished(report) => {
                if let Some(r) = self.runner.as_mut() {
                    if r.running.is_some_and(|id| id != report.report.id) { return; }
                    r.pane = RunnerPane::Results;
                    r.displayed_kind = RunKind::Scenario;
                    r.scenario_steps = report.steps.clone();
                    r.scenario_diagnostics = report.diagnostics.clone();
                    r.scenario_cleanup = report.cleanup.clone();
                    r.running = None;
                    r.progress = None;
                    r.detail = format!("Scenario / {:?}: {} steps; listeners closed: {}, unacknowledged: {}. Summary excludes inputs and payloads.", report.report.status, report.report.results.len(), report.cleanup.iter().filter(|v| v.outcome == rustman_application::runner::scenario::scopes::Cleanup::Acknowledged).count(), report.cleanup.iter().filter(|v| v.outcome == rustman_application::runner::scenario::scopes::Cleanup::Unacknowledged).count());
                    r.report = Some(report.report);
                    self.refresh_runner_results(cx);
                }
                self.set_local_toast_message("Scenario summary ready", cx);
            }
            RunnerUpdate::InputsRequired {
                requirements,
                draft,
            } => {
                self.prompt_runner_inputs(requirements, *draft, cx);
            }

            RunnerUpdate::Reports(reports) => {
                if reports.is_empty() {
                    self.set_local_toast_message("No saved collection runs yet", cx);
                    return;
                }
                let view = cx.entity();
                self.open_deferred_dialog(cx, move |dialog, window, cx| {
                    let layout = ui_layout::DialogLayout::new(window.viewport_size(), px(640.));
                    layout.frame(dialog)
                        .title(tr("Recent collection runs"))
                        .child(Label::new("Up to 10 recent summaries / 2 MiB. Opening a summary never executes requests.").whitespace_normal())
                        .child(
                            layout.pane(px(320.)).overflow_y_scrollbar()
                                .children(reports.iter().enumerate().map(|(index, report)| {
                                    let view = view.clone();
                                    let report = report.clone();
                                    let date = chrono::DateTime::from_timestamp_millis(report.started_at_ms as i64)
                                        .map(|d| d.format("%Y-%m-%d %H:%M UTC").to_string())
                                        .unwrap_or_default();
                                    ui_layout::navigation_list_item(("recent-run", index), cx.theme())
                                        .w_full()
                                        .min_w_0()
                                        .flex_shrink_0()
                                        .px_2()
                                        .py_2()
                                        .child(
                                            v_flex().w_full().min_w_0().gap_1()
                                                .child(Label::new(report.name.clone()).truncate())
                                                .child(Label::new(format!("{:?} / {}", report.status, date))
                                                    .text_xs().text_color(cx.theme().muted_foreground)),
                                        )
                                        .on_click(move |_, window, cx| {
                                            window.close_dialog(cx);
                                            view.update(cx, |this, cx| this.show_runner_report(report.clone(), window, cx));
                                        })
                                })),
                        )
                });
            }
            RunnerUpdate::Catalog {
                catalog,
                profiles,
                loaded,
            } => {
                let view = cx.entity();
                let window = self.window_handle;
                cx.defer(move |cx| {
                    let _ = cx.update_window(window, move |_, window, cx| {
                        view.update(cx, |this, cx| {
                            if this.runner.as_ref().is_some_and(|r| r.catalog.collection != catalog.collection)
                                && this.has_unsaved_scenario(cx) {
                                this.set_local_error_message("Save or discard the scenario draft before changing Runner collections", cx);
                                return;
                            }
                            this.initialize_runner(catalog, window, cx);
                            this.set_runner_profiles(
                                profiles,
                                loaded.as_ref().map(|p| p.id),
                                window,
                                cx,
                            );
                            if let Some(profile) = loaded {
                                this.apply_runner_profile(&profile, window, cx);
                            }
                        });
                    });
                });
            }
            RunnerUpdate::Profiles { profiles, selected } => {
                let view = cx.entity();
                let window = self.window_handle;
                cx.defer(move |cx| {
                    let _ = cx.update_window(window, move |_, window, cx| {
                        view.update(cx, |this, cx| {
                            this.set_runner_profiles(profiles, selected, window, cx)
                        })
                    });
                });
            }
            RunnerUpdate::Started { progress, kind } => {
                if let Some(r) = self.runner.as_mut() {
                    r.pane = RunnerPane::Results;
                    r.displayed_kind = kind;
                    r.running = Some(progress.id);
                    r.progress = Some(progress);
                    r.report = None;
                    r.scenario_steps.clear();
                    r.scenario_diagnostics.clear();
                    r.scenario_cleanup.clear();
                    r.detail = format!("{} execution {}; inputs stay local to this run", kind.label(), r.running.unwrap());
                    r.table.update(cx, |table, cx| {
                        table.delegate_mut().rows.clear();
                        cx.notify();
                    });
                }
            }
            RunnerUpdate::Progress(progress) => {
                if let Some(r) = self
                    .runner
                    .as_mut()
                    .filter(|r| r.running == Some(progress.id))
                {
                    r.progress = Some(progress);
                }
            }
            RunnerUpdate::Finished(report) => {
                if let Some(r) = self
                    .runner
                    .as_mut()
                    .filter(|r| r.running == Some(report.id))
                {
                    r.running = None;
                    r.progress = None;
                    r.displayed_kind = RunKind::Collection;
                    r.scenario_steps.clear();
                    r.scenario_diagnostics.clear();
                    r.scenario_cleanup.clear();
                    r.detail = format!(
                        "{:?}: {} steps in {} ms. No environment values were saved.",
                        report.status,
                        report.results.len(),
                        report.elapsed_ms
                    );
                    r.report = Some(*report);
                    self.refresh_runner_results(cx);
                    self.set_local_toast_message("Collection run finished", cx);
                }
            }
            RunnerUpdate::Failed { id, message } => {
                if let Some(r) = self.runner.as_mut().filter(|r| r.running == Some(id)) {
                    r.running = None;
                    r.progress = None;
                    r.detail = message.clone();
                }
                self.set_local_error_message(message, cx);
            }
        }
        cx.notify();
    }
    fn initialize_runner(
        &mut self,
        catalog: RunCatalog,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.runner.as_ref().is_some_and(|r| r.running.is_some()) {
            return;
        }
        let mut choices = vec![EnvironmentChoice {
            id: None,
            name: "No environment".into(),
        }];
        choices.extend(self.view.environments.iter().filter_map(|e| {
            Some(EnvironmentChoice {
                id: Some(e.id.parse().ok()?),
                name: e.name.clone(),
            })
        }));
        let environment =
            cx.new(|cx| SelectState::new(choices, Some(IndexPath::new(0)), window, cx));
        let iterations = cx.new(|cx| InputState::new(window, cx).default_value("1"));
        let delay = cx.new(|cx| InputState::new(window, cx).default_value("0"));
        let timeout = cx.new(|cx| InputState::new(window, cx).default_value("30000"));
        let table = cx.new(|cx| TableState::new(RunnerTable::new(), window, cx));
        cx.subscribe(&table, |this, table, event: &TableEvent, cx| {
            if let TableEvent::SelectRow(index) = event {
                if let Some(row) = table.read(cx).delegate().rows.get(*index) {
                    if let Some(r) = this.runner.as_mut() {
                        r.detail = format!(
                            "{} / iteration {}: {}. Assertions: {} passed, {} failed. {}",
                            row.name,
                            row.iteration,
                            row.detail,
                            row.passed_tests,
                            row.failed_tests,
                            rules::rule_summary(&row.rules)
                        );
                        if let Some(report) = &r.report {
                            r.detail = format!("Run {} / dataset row {} / {:?}. {}", report.id, row.dataset_row.map_or_else(|| "none".into(), |v| v.to_string()), row.status, r.detail);
                        }
                        if let Some(d) = table.read(cx).delegate().diagnostics.get(*index).and_then(|d| d.as_ref()) {
                            r.detail = format!("Failure stage: {:?}. Step cleanup: {:?}. {}", d.failure, d.cleanup, r.detail);
                            if matches!(d.failure, rustman_application::runner::diagnostics::FailureStage::Deadline | rustman_application::runner::diagnostics::FailureStage::Canceled | rustman_application::runner::diagnostics::FailureStage::Unknown) {
                                r.detail.push_str(" Remote side effects may be unknown; no replay or rollback is implied.");
                            }
                        }
                        for cleanup in r.scenario_cleanup.iter().filter(|c| c.iteration == row.iteration && c.dataset_row == row.dataset_row) {
                            r.detail.push_str(&format!("\nIteration listener cleanup / {}: {:?}", cleanup.scope, cleanup.outcome));
                        }
                        if let Some(id) = table.read(cx).delegate().step_ids.get(*index).copied().flatten() {
                            r.detail = format!("Step {id} / input {}. {}", row.request_id, r.detail);
                        }
                    }
                    cx.notify();
                }
            }
        })
        .detach();
        let profile_name = cx.new(|cx| InputState::new(window, cx).localized_placeholder("Profile name", window, cx));
        let mut subscriptions = vec![];
        for input in [&profile_name, &iterations, &delay, &timeout] {
            subscriptions.push(
                cx.subscribe(input, |_, _, _: &gpui_kit::component::input::InputEvent, cx| {
                    cx.notify()
                }),
            );
        }
        subscriptions.push(cx.subscribe(
            &environment,
            |_, _, _: &gpui_kit::component::select::SelectEvent<Vec<EnvironmentChoice>>, cx| cx.notify(),
        ));
        let scenario_editor = self.runner.as_mut()
            .filter(|r| r.catalog.collection == catalog.collection)
            .and_then(|r| r.scenario_editor.take());
        self.runner = Some(RunnerViewState {
            pane: RunnerPane::Collection,
            scenario_editor,
            _input_subscriptions: subscriptions,
            active: true,
            running: None,
            selected: catalog
                .requests
                .iter()
                .filter(|r| r.supported)
                .map(|r| r.id.to_string())
                .collect(),
            catalog,
            fixtures: vec![],
            rules: vec![],
            profiles: ProfileSet::default(),
            loaded_profile: None,
            profile_selection: cx.new(|cx| SelectState::new(vec![ProfileChoice {id:None, name:"Unsaved configuration".into()}], Some(IndexPath::new(0)), window,cx)),
            profile_name,
            iterations,
            delay,
            timeout,
            environment,
            stop_on_failure: true,
            progress: None,
            report: None,
            displayed_kind: RunKind::Collection,
            scenario_steps: Vec::new(),
            scenario_diagnostics: Vec::new(),
            scenario_cleanup: Vec::new(),
            table,
            filter: 0,
            detail:
                "Choose saved HTTP, GraphQL, unary gRPC, WebSocket echo or MQTT requests, then Run. Unsaved editor changes are not included."
                    .into(),
        });
        self.active_module = AppModule::Rest;
        cx.notify();
    }
    fn show_runner_report(
        &mut self,
        report: RunReport,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.runner.as_ref().is_some_and(|r| r.running.is_some()) {
            self.set_local_toast_message("Stop the active run before opening a saved summary", cx);
            return;
        }
        if self.runner.is_none() {
            self.initialize_runner(
                RunCatalog {
                    collection: report.collection,
                    name: report.name.clone(),
                    requests: Vec::new(),
                },
                window,
                cx,
            );
        }
        if let Some(r) = self.runner.as_mut() {
            r.active = true;
            r.filter = 0;
            r.displayed_kind = RunKind::Collection;
            r.scenario_steps.clear();
                    r.scenario_diagnostics.clear();
                    r.scenario_cleanup.clear();
            r.detail = format!(
                "Saved run / {} / {:?}. Summary only; no requests were executed.",
                report.name, report.status
            );
            r.report = Some(report);
        }
        self.active_module = AppModule::Rest;
        self.refresh_runner_results(cx);
        cx.notify();
    }
    fn prompt_runner_export(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self
            .runner
            .as_ref()
            .and_then(|r| r.report.as_ref())
            .map(|r| r.id.to_string())
        else {
            return;
        };
        let scenario = self.runner.as_ref().is_some_and(|r| r.displayed_kind == RunKind::Scenario);
        let picker = cx.prompt_for_new_path(
            &super::common::default_dialog_directory(),
            Some(if scenario { "rustman-scenario-report.json" } else { "rustman-run-report.json" }),
        );
        cx.spawn(async move |this, cx| {
            let result = picker.await;
            let _ = this.update(cx, |this, cx| {
                this.restore_workspace_focus(cx);
                match result {
                    Ok(Ok(Some(path))) => {
                        this.queue_gui_intent(
                            GuiIntent::ExportRunnerReport { run_id: id, path },
                            cx,
                        );
                    }
                    Ok(Ok(None)) => {
                        this.set_local_toast_message("Runner report export canceled", cx)
                    }
                    _ => this.set_local_error_message("Could not select report destination", cx),
                }
            });
        })
        .detach();
    }
    fn run_selected_collection(&mut self, prompt_inputs: bool, cx: &mut Context<Self>) {
        let Some(r) = self.runner.as_ref() else {
            return;
        };
        let options = parse_options(
            &r.iterations.read(cx).value(),
            &r.delay.read(cx).value(),
            &r.timeout.read(cx).value(),
            r.stop_on_failure,
        );
        let options = match options {
            Ok(options) => options,
            Err(message) => {
                self.set_local_error_message(message, cx);
                return;
            }
        };
        let request_ids: Vec<_> = r
            .catalog
            .requests
            .iter()
            .filter(|request| r.selected.contains(&request.id.to_string()))
            .map(|r| r.id.to_string())
            .collect();
        if let Err(message) = options.validate(request_ids.len()) {
            self.set_local_error_message(message, cx);
            return;
        }
        self.queue_gui_intent(
            GuiIntent::StartRunner {
                prompt_inputs,
                fixtures: r.fixtures.clone(),
                inputs: Default::default(),
                rules: r
                    .rules
                    .iter()
                    .filter(|entry| r.selected.contains(&entry.request_id.to_string()))
                    .cloned()
                    .collect(),
                collection_id: r.catalog.collection.to_string(),
                request_ids,
                environment_id: r
                    .environment
                    .read(cx)
                    .selected_value()
                    .copied()
                    .flatten()
                    .map(|id| id.to_string()),
                options,
            },
            cx,
        );
    }
    pub(super) fn stop_runner(&mut self, cx: &mut Context<Self>) {
        let stopped = self
            .runner
            .as_ref()
            .and_then(|r| r.running)
            .is_some_and(|id| self.tx.cancel_runner(id));
        self.set_local_toast_message(
            if stopped {
                "Stopping active run..."
            } else {
                "No active run"
            },
            cx,
        );
    }
    fn refresh_runner_results(&mut self, cx: &mut Context<Self>) {
        if let Some(r) = self.runner.as_mut() {
            let (rows, step_ids): (Vec<_>, Vec<_>) = r
                .report
                .as_ref()
                .map(|report| {
                    report
                        .results
                        .iter()
                        .enumerate()
                        .filter(|(_, row)| result_matches(r.filter, row.status))
                        .map(|(index,row)|(row.clone(), if r.scenario_steps.is_empty() {None} else {Some(r.scenario_steps[index % r.scenario_steps.len()].step_id)}))
                        .unzip()
                })
                .unwrap_or_default();
            let diagnostics = r.report.as_ref().map(|report| report.results.iter().enumerate()
                .filter(|(_, row)| result_matches(r.filter, row.status))
                .map(|(index, _)| r.scenario_diagnostics.get(index).cloned()).collect()).unwrap_or_default();
            r.table.update(cx, |table, cx| {
                table.delegate_mut().diagnostics = diagnostics;
                table.delegate_mut().rows = rows;
                table.delegate_mut().step_ids = step_ids;
                cx.notify();
            });
        }
    }
    pub(super) fn render_runner_module(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(r) = self.runner.as_ref() else {
            return div().into_any_element();
        };
        let busy = r.running.is_some();
        let field = |title: &'static str, input: &Entity<InputState>| {
            v_flex()
                .w(px(100.))
                .gap_1()
                .child(Label::new(title).text_sm())
                .child(Input::new(input).disabled(busy).w_full())
        };
        let shell = v_flex().size_full().min_h_0().min_w_0().child(self.render_app_header(cx))
            .child(self.workspace_tabs("runner-request-tabs", self.view.request_tabs.len()).menu(true)
                .children(self.view.request_tabs.iter().map(|tab|Tab::new().label(tab.title.clone()))).child(Tab::new().label(tr("Runner")))
                .on_click(cx.listener(|this,index:&usize,_,cx| { if *index < this.view.request_tabs.len() { this.set_active_request_by_tab(*index,cx); cx.notify(); } })))
            .child(self.render_runner_navigation(cx));
        if r.pane == RunnerPane::Scenario {
            return shell.child(div().flex_1().min_h_0().min_w_0().p(PANEL_PADDING)
                .when_some(r.scenario_editor.as_ref(), |view,editor|view.child(editor.clone())))
                .into_any_element();
        }
        if r.pane == RunnerPane::Results {
            return shell.child(v_flex().flex_1().min_h_0().min_w_0().p(PANEL_PADDING).gap_2()
                .child(h_flex().flex_shrink_0().gap_2().flex_wrap()
                    .child(Button::new("runner-history").label(tr("Recent scenarios")).disabled(busy).on_click(cx.listener(|this,_,_,cx|{this.queue_gui_intent(GuiIntent::LoadScenarioReports,cx);})))
                    .child(Button::new("runner-history-collections").label(tr("Recent collections")).disabled(busy).on_click(cx.listener(|this,_,_,cx|{this.queue_gui_intent(GuiIntent::LoadRunnerReports,cx);})))
                    .child(Button::new("runner-result-export").label(tr("Export summary")).disabled(busy || r.report.is_none()).on_click(cx.listener(|this,_,_,cx|this.prompt_runner_export(cx))))
                    .child(Button::new("runner-result-stop").label(tr("Stop")).disabled(!busy).on_click(cx.listener(|this,_,_,cx|this.stop_runner(cx)))))
                .child(self.render_runner_results(cx))).into_any_element();
        }
        shell
            .child(v_flex().flex_1().min_h_0().min_w_0().p(PANEL_PADDING).gap_2()
                .child(h_flex().items_center().flex_wrap().flex_shrink_0().gap_2().child(Label::new(format!("Collection / {}",r.catalog.name)).flex_1().min_w(px(160.)).truncate())
                    .child(Button::new("runner-scenarios").with_size(FORM_CONTROL_SIZE).label(tr("Scenarios")).disabled(busy).tooltip("Author ordered steps with independent bindings and business checks").on_click(cx.listener(|this,_,_,cx| {this.queue_gui_intent(GuiIntent::LoadScenarios,cx);})))
                    .child(Button::new("runner-fixtures").with_size(FORM_CONTROL_SIZE).label(format!("Fixtures ({})",r.fixtures.len())).tooltip("Configure run-owned HTTP, GraphQL, gRPC and WebSocket loopback services").disabled(busy).on_click(cx.listener(|this,_,window,cx|this.edit_runner_fixtures(window,cx))))
                    .child(Button::new("runner-recent").with_size(FORM_CONTROL_SIZE).label(tr("Recent collections")).disabled(busy).on_click(cx.listener(|this,_,_,cx| {this.queue_gui_intent(GuiIntent::LoadRunnerReports,cx);})))
                    .child(Button::new("runner-recent-scenarios").with_size(FORM_CONTROL_SIZE).label(tr("Recent scenarios")).disabled(busy).on_click(cx.listener(|this,_,_,cx| {this.queue_gui_intent(GuiIntent::LoadScenarioReports,cx);})))
                    .child(Button::new("runner-export").with_size(FORM_CONTROL_SIZE).label(tr("Export")).disabled(busy || r.report.is_none()).tooltip(tr("Summary only; review user-defined names before sharing"))
                        .on_click(cx.listener(|this,_,_,cx|this.prompt_runner_export(cx))))
                    .child(Button::new("runner-inputs").with_size(FORM_CONTROL_SIZE).label(tr("Inputs")).tooltip(tr("Preview run-local variables and JSON dataset before running")).disabled(busy || r.selected.is_empty()).on_click(cx.listener(|this,_,_,cx|this.run_selected_collection(true,cx))))
                    .child(Button::new("runner-run").primary().with_size(FORM_CONTROL_SIZE).label(tr("Run collection")).disabled(busy || r.selected.is_empty()).on_click(cx.listener(|this,_,_,cx|this.run_selected_collection(false,cx))))
                    .child(Button::new("runner-stop").with_size(FORM_CONTROL_SIZE).label(tr("Stop")).disabled(!busy).on_click(cx.listener(|this,_,_,cx|this.stop_runner(cx)))))
                .child(self.render_runner_profiles(cx))
                .child(Label::new("Saved HTTP, GraphQL query/mutation, unary gRPC, WebSocket echo and explicit MQTT scenarios. Variables stay local; no retries.").text_sm().whitespace_normal())
                .child(h_flex().items_end().flex_wrap().gap(WORKSPACE_GAP)
                    .child(v_flex().w(px(200.)).gap_1().child(Label::new(tr("Environment")).text_sm()).child(Select::new(&r.environment).disabled(busy).w_full()))
                    .child(field("Iterations",&r.iterations)).child(field("Delay (ms)",&r.delay)).child(field("Timeout (ms)",&r.timeout))
                    .child(Checkbox::new("runner-fail-fast").label(tr("Stop on failure")).checked(r.stop_on_failure).disabled(busy).on_click(cx.listener(|this,value:&bool,_,cx| {
                        if let Some(r) = this.runner.as_mut() { r.stop_on_failure = *value; } cx.notify(); }))))
                .child(Label::new(format!("Execution order / {} selected",r.selected.len())).text_sm())
                .child(v_flex().h(px(132.)).flex_shrink_0().min_h_0().overflow_y_scrollbar()
                    .children(r.catalog.requests.iter().enumerate().map(|(index,request)| {
                        let id = request.id.to_string();
                        h_flex().items_center().flex_shrink_0().gap_2().py_1()
                            .child(Checkbox::new(("runner-request",index)).checked(r.selected.contains(&id)).disabled(busy || !request.supported)
                                .on_click(cx.listener(move |this,value:&bool,_,cx| { if let Some(r) = this.runner.as_mut() { if *value { r.selected.insert(id.clone()); } else { r.selected.remove(&id); } } cx.notify(); })))
                            .child(Label::new(format!("{}. {}{}",index+1,request.name,request.unsupported_reason.as_deref().map_or(String::new(), |reason|format!(" ({reason})")))).flex_1().min_w_0().truncate())
                            .child(Button::new(("runner-rules",index)).ghost().small().label(format!("Rules ({})",r.rules.iter().find(|entry|entry.request_id==request.id).map_or(0,|entry|entry.rules.assertions.len()+entry.rules.extractors.len()))).disabled(busy || !request.supported)
                                .on_click(cx.listener({let id=request.id; move |this,_,window,cx|this.edit_runner_rules(id,window,cx)})))
                            .child(Button::new(("runner-up",index)).ghost().small().icon(IconName::ChevronUp).accessibility_label(tr("Move request up")).tooltip(tr("Move request up")).disabled(busy || index==0)
                                .on_click(cx.listener(move |this,_,_,cx| { if let Some(r) = this.runner.as_mut() { if index>0 { r.catalog.requests.swap(index,index-1); } } cx.notify(); })))
                            .child(Button::new(("runner-down",index)).ghost().small().icon(IconName::ChevronDown).accessibility_label(tr("Move request down")).tooltip(tr("Move request down")).disabled(busy || index+1==r.catalog.requests.len())
                                .on_click(cx.listener(move |this,_,_,cx| { if let Some(r) = this.runner.as_mut() { if index+1<r.catalog.requests.len() { r.catalog.requests.swap(index,index+1); } } cx.notify(); })))
                    })))
                .child(self.render_runner_results(cx)))
            .into_any_element()
    }
}

fn runner_phase(progress: &RunProgress) -> &str {
    progress
        .active
        .as_deref()
        .unwrap_or(if progress.completed == 0 {
            "Starting"
        } else if progress.completed < progress.total {
            "Waiting for next step"
        } else {
            "Finishing"
        })
}

fn result_matches(filter: usize, status: StepStatus) -> bool {
    match filter {
        1 => status == StepStatus::Passed,
        2 => matches!(
            status,
            StepStatus::Failed | StepStatus::TimedOut | StepStatus::Canceled
        ),
        3 => status == StepStatus::Skipped,
        _ => true,
    }
}
fn parse_options(
    iterations: &str,
    delay: &str,
    timeout: &str,
    stop_on_failure: bool,
) -> Result<RunOptions, String> {
    let error = || "Runner settings must be whole non-negative numbers".to_string();
    Ok(RunOptions {
        iterations: iterations.trim().parse().map_err(|_| error())?,
        delay_ms: delay.trim().parse().map_err(|_| error())?,
        timeout_ms: timeout.trim().parse().map_err(|_| error())?,
        stop_on_failure,
    })
}
