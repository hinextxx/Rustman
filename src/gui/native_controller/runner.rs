use super::*;
use crate::gui::runner::RunnerUpdate;
use rustman_application::runner::{RunOptions, RunProgress, RunReport};
use tokio::sync::watch;
#[path = "runner/scenarios.rs"]
mod scenarios;

pub(super) struct RunnerJob {
    id: ExecutionId,
    token: CancellationToken,
    progress: watch::Receiver<RunProgress>,
}
impl RunnerJob {
    pub(super) fn cancel(&self) { self.token.cancel(); }
}
impl Drop for RunnerJob {
    fn drop(&mut self) {
        self.token.cancel();
    }
}

impl NativeGuiController {
    pub(super) async fn export_runner_report(
        &self,
        id: &str,
        path: std::path::PathBuf,
    ) -> Result<(), String> {
        let id = parse_id::<ExecutionId>(id, "run")?;
        if let Some(report) = self.last_scenario_report.as_ref().filter(|r| r.report.id == id) {
            super::files::write_export_file(path, report.export().map_err(storage)?).await?;
            self.toast("Exported scenario summary; step inputs and event bodies are excluded").await;
            return Ok(());
        }
        let report = if let Some(report) = self.last_run_report.as_ref().filter(|r| r.id == id) {
            report.clone()
        } else {
            self.workspace
                .recent_runs()
                .await
                .map_err(storage)?
                .into_iter()
                .find(|r| r.id == id)
                .ok_or("Run summary is no longer retained")?
        };
        let content =
            rustman_application::runner::reports::export_report(&report).map_err(storage)?;
        super::files::write_export_file(path, content).await?;
        self.toast("Exported runner summary; request and response payloads are excluded")
            .await;
        Ok(())
    }
    pub(super) async fn load_runner(&self, collection: &str) -> Result<(), String> {
        if self.runner.is_some() {
            return Err("Stop the active collection run before choosing another collection".into());
        }
        let grpc = rustman_application::grpc::GrpcService::new(
            rustman_network::grpc::GrpcClient::new(tokio::runtime::Handle::current()),
        );
        let catalog = self
            .workspace
            .runner_catalog(parse_id(collection, "collection")?, Some(&grpc))
            .await
            .map_err(storage)?;
        self.tx
            .send(GuiUpdate::Runner(RunnerUpdate::Catalog {
                catalog,
                profiles: self.workspace.run_profiles().await.map_err(storage)?,
                loaded: None,
            }))
            .await
            .map_err(|_| "The GUI is unavailable".into())
    }
    pub(super) async fn load_runner_profile(
        &self,
        id: rustman_application::domain::RunProfileId,
    ) -> Result<(), String> {
        if self.runner.is_some() {
            return Err("Stop the active run before loading a profile".into());
        }
        let grpc = rustman_application::grpc::GrpcService::new(
            rustman_network::grpc::GrpcClient::new(tokio::runtime::Handle::current()),
        );
        self.workspace
            .capture_profile(id, Some(&grpc))
            .await
            .map_err(storage)?;
        let profiles = self.workspace.run_profiles().await.map_err(storage)?;
        let profile = profiles
            .profiles
            .iter()
            .find(|p| p.id == id)
            .cloned()
            .ok_or("Profile no longer exists")?;
        let catalog = self
            .workspace
            .runner_catalog(profile.collection, Some(&grpc))
            .await
            .map_err(storage)?;
        self.tx
            .send(GuiUpdate::Runner(RunnerUpdate::Catalog {
                catalog,
                profiles,
                loaded: Some(Box::new(profile)),
            }))
            .await
            .map_err(|_| "The GUI is unavailable".into())
    }
    pub(super) async fn save_runner_profile(
        &self,
        profile: rustman_application::runner::RunProfile,
        expected: Option<rustman_application::records::RecordRevision>,
    ) -> Result<(), String> {
        if self.runner.is_some() {
            return Err("Stop the active run before saving a profile".into());
        }
        let id = profile.id;
        let grpc = rustman_application::grpc::GrpcService::new(
            rustman_network::grpc::GrpcClient::new(tokio::runtime::Handle::current()),
        );
        let profiles = self
            .workspace
            .save_run_profile(profile, expected, Some(&grpc))
            .await
            .map_err(storage)?;
        self.tx
            .send(GuiUpdate::Runner(RunnerUpdate::Profiles {
                profiles,
                selected: Some(id),
            }))
            .await
            .map_err(|_| "The GUI is unavailable".to_string())?;
        self.toast("Saved run profile").await;
        Ok(())
    }
    pub(super) async fn delete_runner_profile(
        &self,
        id: rustman_application::domain::RunProfileId,
        expected: Option<rustman_application::records::RecordRevision>,
    ) -> Result<(), String> {
        if self.runner.is_some() {
            return Err("Stop the active run before deleting a profile".into());
        }
        let profiles = self
            .workspace
            .delete_run_profile(id, expected)
            .await
            .map_err(storage)?;
        self.tx
            .send(GuiUpdate::Runner(RunnerUpdate::Profiles {
                profiles,
                selected: None,
            }))
            .await
            .map_err(|_| "The GUI is unavailable".to_string())?;
        self.toast("Deleted run profile; requests are unchanged")
            .await;
        Ok(())
    }
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn start_runner_with_inputs(
        &mut self,
        prompt_inputs: bool,
        fixtures: Vec<rustman_application::domain::runner::WorkflowFixture>,
        inputs: rustman_application::runner::inputs::RuntimeInputs,
        collection: &str,
        ids: Vec<String>,
        environment: Option<String>,
        options: RunOptions,
        rules: Vec<rustman_application::domain::runner_rules::RequestRules>,
    ) -> Result<(), String> {
        if self.runner.is_some() {
            return Err("A collection run is already active; use Stop first".into());
        }
        let ids = ids
            .iter()
            .map(|id| parse_id(id, "request"))
            .collect::<Result<Vec<_>, _>>()?;
        let environment = environment
            .map(|id| parse_id(&id, "environment"))
            .transpose()?;
        let grpc = rustman_application::grpc::GrpcService::new(
            rustman_network::grpc::GrpcClient::new(tokio::runtime::Handle::current()),
        );
        let mut plan = self
            .workspace
            .capture_run(
                parse_id(collection, "collection")?,
                &ids,
                environment,
                options.clone(),
                Some(&grpc),
            )
            .await
            .map_err(storage)?;
        plan.apply_rules(&rules)?;
        plan.set_fixtures(fixtures.clone())?;
        let projection = self.workspace.navigation_projection().await.map_err(storage)?;
        let mut preparation = rustman_application::tls::preparation_options(
            &projection.workspace.workspace.value,
            &self.preparation_options,
        );
        if prompt_inputs || (inputs.variables.is_empty()
            && inputs.api_keys.is_empty()
            && inputs.dataset.is_empty()
            && plan
                .check_inputs(&preparation.authentication, false)
                .is_err())
        {
            let requirements = plan.runtime_input_requirements(&preparation.authentication)?;
            self.tx
                .send(GuiUpdate::Runner(RunnerUpdate::InputsRequired {
                    requirements,
                    draft: Box::new(rustman_application::runner::RunProfile {
                        fixtures,
                        id: Default::default(),
                        name: "Runtime configuration".into(),
                        collection: parse_id(collection, "collection")?,
                        request_ids: ids,
                        environment,
                        options,
                        rules,
                    }),
                }))
                .await
                .map_err(|_| "The GUI is unavailable")?;
            return Ok(());
        }
        preparation.authentication =
            plan.bind_inputs(inputs, &preparation.authentication, false)?;
        let executor =
            rustman_runner_host::executor(grpc, self.script_executor.clone(), preparation);
        let id = ExecutionId::new();
        let token = CancellationToken::new();
        let initial = RunProgress {
            id,
            completed: 0,
            total: plan.total(),
            active: None,
        };
        let (updates, progress) = watch::channel(initial.clone());
        self.rx.controls().register_runner(id, token.clone());
        self.runner = Some(RunnerJob {
            id,
            token: token.clone(),
            progress,
        });
        let started = chrono::Utc::now().timestamp_millis().max(0) as u64;
        let output = self.internal_tx.clone();
        self.tasks.spawn(async move {
            let result = tokio::spawn(async move {
                rustman_application::runner::fixtures::run_with_fixtures(
                    plan,
                    id,
                    started,
                    &executor,
                    &executor.http.preparation.authentication,
                    token,
                    updates,
                    rustman_runner_host::local_fixtures(),
                )
                .await
            })
            .await
            .unwrap_or_else(|_| {
                Err("Collection runner task failed; no automatic retry was attempted".to_string())
            });
            let _ = output
                .send(NativeControllerEvent::Runner { id, result })
                .await;
        });
        let _ = self
            .tx
            .send(GuiUpdate::Runner(RunnerUpdate::Started { progress: initial, kind: crate::gui::runner::RunKind::Collection }))
            .await;
        Ok(())
    }
    pub(super) async fn publish_runner_progress(&mut self) {
        if let Some(job) = self.runner.as_mut() {
            if job.progress.has_changed().unwrap_or(false) {
                let update = job.progress.borrow_and_update().clone();
                let _ = self
                    .tx
                    .send(GuiUpdate::Runner(RunnerUpdate::Progress(update)))
                    .await;
            }
        }
    }
    pub(super) async fn finish_runner(
        &mut self,
        id: ExecutionId,
        result: Result<RunReport, String>,
    ) {
        if self.runner.as_ref().is_none_or(|job| job.id != id) {
            return;
        }
        self.rx.controls().finish_runner(id);
        self.runner = None;
        let mut persistence_warning = None;
        let update = match result {
            Ok(report) => {
                self.last_run_report = Some(report.clone());
                if let Err(error) = self.workspace.save_run_report(&report).await {
                    if self.closing {
                        self.cleanup_failed.store(true, std::sync::atomic::Ordering::Release);
                    }
                    persistence_warning = Some(format!(
                        "Run finished, but its summary was not saved: {error}. Export it before closing."
                    ));
                }
                RunnerUpdate::Finished(Box::new(report))
            }
            Err(message) => RunnerUpdate::Failed { id, message },
        };
        let _ = self.tx.send(GuiUpdate::Runner(update)).await;
        if let Some(warning) = persistence_warning {
            self.toast(warning).await;
        }
    }
}
