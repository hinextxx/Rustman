//! Positive allowlist: no user strings, identities, payloads, paths or raw errors.
use crate::{
    desktop_workspace::DesktopWorkspaceProjection,
    runner::{
        diagnostics::FailureStage,
        scenario::{scopes::Cleanup, ScenarioReport},
    },
};
use serde::Serialize;

#[derive(Clone, Debug, Default, Serialize)]
pub struct ControllerResources {
    pub tracked_tasks: usize,
    pub active_executions: usize,
    pub pending_http: usize,
    pub open_websockets: usize,
    pub runner_active: bool,
    pub oauth_active: bool,
    pub closing: bool,
    pub cleanup_failed: bool,
    pub session_save_failed: bool,
}
#[derive(Clone, Debug, Serialize)]
struct Counts {
    collections: usize,
    requests: usize,
    environments: usize,
    history: usize,
    recovery_drafts: usize,
    open_requests: usize,
    dirty_requests: usize,
}
#[derive(Clone, Debug, Serialize)]
struct FailureCount {
    category: FailureStage,
    count: usize,
}
#[derive(Clone, Debug, Serialize)]
struct ScenarioSummary {
    steps: usize,
    failures: Vec<FailureCount>,
    cleanup_acknowledged: usize,
    cleanup_unacknowledged: usize,
}
#[derive(Clone, Debug, Serialize)]
pub struct DiagnosticSnapshot {
    format: &'static str,
    version: u32,
    package_version: &'static str,
    os: &'static str,
    architecture: &'static str,
    debug_assertions: bool,
    source_revision: Option<&'static str>,
    compiled_capabilities: [&'static str; 5],
    observation_scope: &'static str,
    workspace: Counts,
    controller: ControllerResources,
    process_worker_count: Option<usize>,
    last_scenario_in_this_controller: Option<ScenarioSummary>,
}
impl DiagnosticSnapshot {
    pub fn capture(
        projection: &DesktopWorkspaceProjection,
        controller: ControllerResources,
        report: Option<&ScenarioReport>,
    ) -> Self {
        let w = &projection.workspace;
        let summary = report.map(|r| {
            let failures = [
                FailureStage::None,
                FailureStage::Preparation,
                FailureStage::Transport,
                FailureStage::Protocol,
                FailureStage::BusinessRule,
                FailureStage::Deadline,
                FailureStage::Canceled,
                FailureStage::Skipped,
                FailureStage::Unknown,
            ]
            .into_iter()
            .map(|category| FailureCount {
                category,
                count: r
                    .diagnostics
                    .iter()
                    .filter(|d| d.failure == category)
                    .count(),
            })
            .collect();
            ScenarioSummary {
                steps: r.diagnostics.len(),
                failures,
                cleanup_acknowledged: r
                    .cleanup
                    .iter()
                    .filter(|c| c.outcome == Cleanup::Acknowledged)
                    .count(),
                cleanup_unacknowledged: r
                    .cleanup
                    .iter()
                    .filter(|c| c.outcome == Cleanup::Unacknowledged)
                    .count(),
            }
        });
        Self { format: "rustman-diagnostics", version: 1, package_version: env!("CARGO_PKG_VERSION"),
            os: std::env::consts::OS, architecture: std::env::consts::ARCH, debug_assertions: cfg!(debug_assertions), source_revision: None,
            compiled_capabilities: ["native_network_adapters", "industrial_worker_bridge", "turso_storage", "isolated_scripts", "scenario_runner"],
            observation_scope: "Controller-owned resources only; compiled capabilities are not health checks; null means unavailable. No worker process census is performed.",
            workspace: Counts { collections: w.collections.len(), requests: w.requests.len(), environments: w.environments.len(), history: w.history.len(), recovery_drafts: w.recovery_drafts.len(), open_requests: projection.open_requests.len(), dirty_requests: projection.open_requests.iter().filter(|r|r.is_dirty).count() },
            controller, process_worker_count: None, last_scenario_in_this_controller: summary }
    }
    pub fn encode(&self) -> Result<String, &'static str> {
        let content =
            serde_json::to_string_pretty(self).map_err(|_| "Could not encode diagnostics")?;
        if content.len() > 16 * 1024 {
            return Err("Diagnostic snapshot exceeds its export budget");
        }
        Ok(content)
    }
}
