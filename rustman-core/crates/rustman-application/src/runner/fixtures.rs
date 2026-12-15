//! Application-owned fixture lifecycle. Hosts supply an isolated simulator port.
use super::{RunPlan, RunProgress, RunReport, RunnerExecutor};
use crate::{authentication::AuthenticationSession, simulators::LocalSimulators};
use rustman_domain::{
    runner::{FixtureKind, WorkflowFixture},
    ExecutionId,
};
use rustman_simulator_api::SimulatorId;
mod configuration;
pub use configuration::{capture_configuration, validate_fixtures};
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;

impl RunPlan {
    pub fn set_fixtures(&mut self, fixtures: Vec<WorkflowFixture>) -> Result<(), String> {
        validate_fixtures(&fixtures)?;
        for f in &fixtures {
            let environment_collision = self.environment.as_ref().is_some_and(|e| {
                e.value
                    .entries
                    .iter()
                    .any(|r| r.enabled && r.key.trim() == f.variable)
            });
            let request_collision = self.requests.iter().any(|r| {
                r.definition
                    .variables
                    .iter()
                    .any(|v| v.enabled && v.key.trim() == f.variable)
                    || r.rules.extractors.iter().any(|e| e.variable == f.variable)
            });
            if environment_collision || request_collision {
                return Err(format!(
                    "Fixture variable {} conflicts with saved inputs or extractors",
                    f.variable
                ));
            }
        }
        self.fixtures = fixtures;
        Ok(())
    }
}
struct Lease {
    services: LocalSimulators,
    ids: Vec<SimulatorId>,
}
impl Lease {
    async fn close(&mut self) -> Result<(), String> {
        let mut failed = false;
        let mut failed_ids = vec![];
        while let Some(id) = self.ids.last().cloned() {
            if self.services.stop(id.clone()).await.is_err() {
                failed_ids.push(id);
                failed = true;
            }
            self.ids.pop();
        }
        self.ids = failed_ids;
        if failed {
            Err("A workflow fixture could not be stopped".into())
        } else {
            Ok(())
        }
    }
}
impl Drop for Lease {
    fn drop(&mut self) {
        if self.ids.is_empty() {
            return;
        }
        let ids = std::mem::take(&mut self.ids);
        let services = self.services.clone();
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                for id in ids {
                    let _ = services.stop(id).await;
                }
            });
        }
    }
}
/// Preflight precedes all listeners. Cleanup is awaited before reporting completion.
#[allow(clippy::too_many_arguments)]
pub async fn run_with_fixtures(
    mut plan: RunPlan,
    id: ExecutionId,
    started: u64,
    executor: &dyn RunnerExecutor,
    session: &AuthenticationSession,
    cancellation: CancellationToken,
    progress: watch::Sender<RunProgress>,
    services: LocalSimulators,
) -> Result<RunReport, String> {
    plan.check_inputs(session, false)?;
    // Rules may have changed since fixture configuration was applied.
    plan.set_fixtures(plan.fixtures.clone())?;
    let mut lease = Lease {
        services,
        ids: vec![],
    };
    let result = async {
        let mut values = vec![];
        for fixture in &plan.fixtures {
            if cancellation.is_cancelled() {
                break;
            }
            let instance = lease
                .services
                .start(configuration::profile(fixture)?)
                .await
                .map_err(|_| "Could not start a loopback workflow fixture")?;
            lease.ids.push(instance.id);
            if !instance.bound_address.ip().is_loopback() {
                return Err("Workflow fixture returned a non-loopback endpoint".into());
            }
            let endpoint = match fixture.kind {
                FixtureKind::Websocket => instance.endpoints.iter().find(|e| e.name == "Echo"),
                _ => instance.endpoints.first(),
            }
            .ok_or("Workflow fixture is missing the required endpoint")?;
            values.push((fixture.variable.clone(), endpoint.uri.clone()));
        }
        super::rules::merge_extracted(
            &mut plan.environment,
            plan.workspace,
            values,
            &mut Default::default(),
        )
        .map_err(|_| "Fixture variable limit exceeded")?;
        Ok(super::run_collection(plan, id, started, executor, cancellation, progress).await)
    }
    .await;
    lease.close().await?;
    result
}
