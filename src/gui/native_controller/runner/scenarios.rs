//! Native scenario commands reuse the Runner job, priority Stop and shared host.
use super::*;
use rustman_application::{
    domain::{scenario::ScenarioProfile, RunProfileId},
    records::RecordRevision,
    runner::{inputs::RuntimeInputs, scenario::ScenarioReport},
};

impl NativeGuiController {
    pub(in crate::gui::native_controller) async fn review_scenario(&self, profile: ScenarioProfile) -> Result<(), String> {
        let grpc = rustman_runner_host::grpc_service();
        let captured = self.workspace.capture_scenario(profile, Some(&grpc)).await.map_err(storage)?;
        let projection = self.workspace.navigation_projection().await.map_err(storage)?;
        let options = rustman_application::tls::preparation_options(&projection.workspace.workspace.value, &self.preparation_options);
        let review = captured.review(&options)?;
        self.tx.send(GuiUpdate::Runner(RunnerUpdate::ScenarioReview(review))).await.map_err(|_| "GUI unavailable".into())
    }
    pub(in crate::gui::native_controller) async fn load_scenario_reports(&self) -> Result<(), String> {
        if self.runner.is_some() { return Err("Stop the active run before opening summaries".into()); }
        let reports = self.workspace.scenario_reports().list().await.map_err(storage)?;
        self.tx.send(GuiUpdate::Runner(RunnerUpdate::ScenarioReports(reports))).await.map_err(|_|"GUI unavailable".into())
    }
    pub(in crate::gui::native_controller) async fn load_scenario_result(&mut self, id: ExecutionId) -> Result<(), String> {
        if self.runner.is_some() { return Err("Stop the active run before opening a summary".into()); }
        let report = self.workspace.scenario_reports().list().await.map_err(storage)?.into_iter()
            .find(|r|r.report.id==id).ok_or("Scenario summary is no longer retained")?;
        self.last_scenario_report = Some(report.clone());
        self.tx.send(GuiUpdate::Runner(RunnerUpdate::ScenarioFinished(Box::new(report)))).await.map_err(|_|"GUI unavailable".into())
    }
    pub(in crate::gui::native_controller) async fn export_scenario_bundle(&self, id: RunProfileId, path: std::path::PathBuf) -> Result<(), String> {
        if self.runner.is_some() { return Err("Stop the active run before exporting".into()); }
        let content = self.workspace.export_scenario_bundle(id, Some(&rustman_runner_host::grpc_service())).await.map_err(storage)?;
        super::super::files::write_export_file(path, content).await?;
        self.toast("Exported saved scenario inputs; review user-entered content before sharing").await;
        Ok(())
    }
    pub(in crate::gui::native_controller) async fn preview_scenario_import(&mut self, path: std::path::PathBuf) -> Result<(), String> {
        if self.runner.is_some() { return Err("Stop the active run before importing".into()); }
        self.pending_exchange = None;
        let text = super::super::blocking_import(move || super::super::read_import_text(&path, rustman_application::exchange::MAX_EXCHANGE_BYTES)).await?;
        let plan = self.workspace.preview_scenario_import(&text, Some(&rustman_runner_host::grpc_service())).await.map_err(storage)?;
        let preview = plan.preview.clone();
        let preview_id = uuid::Uuid::new_v4();
        self.pending_exchange = Some((preview_id, plan));
        self.tx.send(GuiUpdate::NativeCollectionPreview { preview_id, preview }).await.map_err(|_|"GUI unavailable".into())
    }
    pub(in crate::gui::native_controller) async fn load_scenarios(&self) -> Result<(), String> {
        if self.runner.is_some() {
            return Err("Stop the active run before editing scenarios".into());
        }
        let profiles = self
            .workspace
            .scenario_repository()
            .list()
            .await
            .map_err(storage)?;
        self.tx
            .send(GuiUpdate::Runner(RunnerUpdate::Scenarios {
                profiles,
                selected: None,
                open: true,
            }))
            .await
            .map_err(|_| "The GUI is unavailable".into())
    }
    pub(in crate::gui::native_controller) async fn save_scenario(
        &self,
        profile: ScenarioProfile,
        expected: Option<RecordRevision>,
    ) -> Result<(), String> {
        if self.runner.is_some() {
            return Err("Stop the active run before saving a scenario".into());
        }
        let id = profile.id;
        let grpc = rustman_runner_host::grpc_service();
        let profiles = self
            .workspace
            .save_scenario(profile, expected, Some(&grpc))
            .await
            .map_err(storage)?;
        self.tx
            .send(GuiUpdate::Runner(RunnerUpdate::Scenarios {
                profiles,
                selected: Some(id),
                open: false,
            }))
            .await
            .map_err(|_| "The GUI is unavailable")?;
        self.toast("Saved scenario; no requests were executed")
            .await;
        Ok(())
    }
    pub(in crate::gui::native_controller) async fn delete_scenario(
        &self,
        id: RunProfileId,
        expected: Option<RecordRevision>,
    ) -> Result<(), String> {
        if self.runner.is_some() {
            return Err("Stop the active run before deleting a scenario".into());
        }
        let profiles = self
            .workspace
            .scenario_repository()
            .delete(id, expected)
            .await
            .map_err(storage)?;
        self.tx
            .send(GuiUpdate::Runner(RunnerUpdate::Scenarios {
                profiles,
                selected: None,
                open: false,
            }))
            .await
            .map_err(|_| "The GUI is unavailable")?;
        self.toast("Deleted scenario; saved requests are unchanged")
            .await;
        Ok(())
    }
    pub(in crate::gui::native_controller) async fn start_scenario(
        &mut self,
        id: RunProfileId,
        inputs: RuntimeInputs,
        prompt_inputs: bool,
        write_review: Option<Box<ScenarioProfile>>,
    ) -> Result<(), String> {
        if self.runner.is_some() {
            return Err("A run is already active; use Stop first".into());
        }
        let profile = self
            .workspace
            .scenario_repository()
            .list()
            .await
            .map_err(storage)?
            .profiles
            .into_iter()
            .find(|p| p.id == id)
            .ok_or("Saved scenario no longer exists")?;
        let writes=profile.steps.iter().any(|s|matches!(s.action,rustman_application::domain::scenario::StepAction::ModbusWriteReadback{..}));
        if write_review.as_deref().is_some_and(|review|review!=&profile){return Err("Scenario changed after write review; run again and review the current targets".into());}
        let review_profile=profile.clone();
        let grpc = rustman_runner_host::grpc_service();
        let mut captured = self
            .workspace
            .capture_scenario(profile, Some(&grpc))
            .await
            .map_err(storage)?;
        let projection = self.workspace.navigation_projection().await.map_err(storage)?;
        let mut preparation = rustman_application::tls::preparation_options(
            &projection.workspace.workspace.value,
            &self.preparation_options,
        );
        captured.review(&preparation)?;
        if (writes && write_review.is_none()) || prompt_inputs
            || (inputs.variables.is_empty()
                && inputs.api_keys.is_empty()
                && inputs.dataset.is_empty()
                && captured
                    .check_inputs(&preparation.authentication, false)
                    .is_err())
        {
            let requirements = captured
                .runtime_input_requirements(&preparation.authentication)?;
            self.tx
                .send(GuiUpdate::Runner(RunnerUpdate::ScenarioInputsRequired {
                    write_review:writes.then(||Box::new(review_profile)),
                    requirements,
                    id,
                }))
                .await
                .map_err(|_| "The GUI is unavailable")?;
            return Ok(());
        }
        preparation.authentication =
            captured
                .bind_inputs(inputs, &preparation.authentication, false)?;
        if !captured.review(&preparation)?.unavailable_credentials.is_empty() {
            return Err("A scenario session credential is unavailable; authorize it before Run. Nothing was sent".into());
        }
        if let Some(review)=write_review {captured.authorize_industrial_writes(&review)?;}
        let executor =
            rustman_runner_host::executor(grpc, self.script_executor.clone(), preparation);
        let id = ExecutionId::new();
        let token = CancellationToken::new();
        let initial = RunProgress {
            id,
            completed: 0,
            total: captured.total(),
            active: None,
        };
        let (updates, progress) = watch::channel(initial.clone());
        self.rx.controls().register_runner(id, token.clone());
        self.runner = Some(RunnerJob {
            id,
            token: token.clone(),
            progress,
        });
        let output = self.internal_tx.clone();
        let started = chrono::Utc::now().timestamp_millis().max(0) as u64;
        self.tasks.spawn(async move {
            let result =
                tokio::spawn(
                    async move { captured.run(id, started, &executor, token, updates).await },
                )
                .await
                .map_err(|_| "Scenario task failed; no automatic retry was attempted".to_string());
            let _ = output
                .send(NativeControllerEvent::Scenario { id, result })
                .await;
        });
        let _ = self
            .tx
            .send(GuiUpdate::Runner(RunnerUpdate::Started { progress: initial, kind: crate::gui::runner::RunKind::Scenario }))
            .await;
        Ok(())
    }
    pub(in crate::gui::native_controller) async fn finish_scenario(
        &mut self,
        id: ExecutionId,
        result: Result<ScenarioReport, String>,
    ) {
        if self.runner.as_ref().is_none_or(|job| job.id != id) {
            return;
        }
        self.rx.controls().finish_runner(id);
        self.runner = None;
        let update = match result {
            Ok(report) => {
                self.last_scenario_report = Some(report.clone());
                if let Err(error) = self.workspace.scenario_reports().save(&report).await {
                    if self.closing {
                        self.cleanup_failed
                            .store(true, std::sync::atomic::Ordering::Release);
                    }
                    self.toast(format!("Scenario finished, but its summary was not saved: {error}. Export before closing.")).await;
                }
                RunnerUpdate::ScenarioFinished(Box::new(report))
            }
            Err(message) => RunnerUpdate::Failed { id, message },
        };
        let _ = self.tx.send(GuiUpdate::Runner(update)).await;
    }
    pub(in crate::gui::native_controller) async fn load_scenario_report(
        &mut self,
    ) -> Result<(), String> {
        if self.runner.is_some() {
            return Err("Stop the active run before opening a saved summary".into());
        }
        let report = self
            .workspace
            .scenario_reports()
            .latest()
            .await
            .map_err(storage)?
            .ok_or("No saved scenario summary yet")?;
        self.last_scenario_report = Some(report.clone());
        self.tx
            .send(GuiUpdate::Runner(RunnerUpdate::ScenarioFinished(Box::new(
                report,
            ))))
            .await
            .map_err(|_| "The GUI is unavailable".into())
    }
}
