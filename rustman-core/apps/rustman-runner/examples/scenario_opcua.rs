//! Real OPC UA batch reads and bounded fresh notification snapshots via isolated workers.
use rustman_application::{
    desktop_workspace::DesktopWorkspace,
    domain::{
        request::OpcUaDefinition,
        runner_rules::{Assertion, StepRules},
        scenario::{ScenarioProfile, ScenarioSource, ScenarioStep, StepAction},
        ExecutionId, RunProfileId, StepId,
    },
    runner::{RunOptions, RunProgress, RunStatus, StepStatus},
};
use rustman_infrastructure::storage::{StorageLimits, TursoStorageClient};
use rustman_iot_api::simulation::*;
use rustman_iot_api::*;
use rustman_iot_client::ChildBackendClient;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio_util::sync::CancellationToken;
type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
#[tokio::main]
async fn main() -> Result<()> {
    tokio::time::timeout(Duration::from_secs(180), qualify()).await?
}
async fn qualify() -> Result<()> {
    let root = PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?)
        .join("scenario-opcua")
        .join(ExecutionId::new().to_string());
    tokio::fs::create_dir_all(&root).await?;
    let owner = TursoStorageClient::connect(
        &PathBuf::from(std::env::var("CARGO_TARGET_DIR")?).join("debug/rustman-storaged"),
        &root.join("workspace.db"),
        StorageLimits::default(),
    )
    .await?;
    let result = exercise(&owner, &root).await;
    owner.close().await;
    result?;
    println!("PASS: actual OPC UA batch reads, changing notification snapshots, business/quality/truncation rejection, no-change deadline, Stop and isolated cleanup; {}",root.display());
    Ok(())
}
async fn exercise(owner: &TursoStorageClient, root: &Path) -> Result<()> {
    for mode in [
        "read",
        "notifications",
        "failed-check",
        "bad-node",
        "bad-monitored-node",
        "unchanged",
        "cancel",
        "truncated",
    ] {
        let mut worker = ChildBackendClient::spawn(std::env::var("RUSTMAN_IOTD_PATH")?)?;
        let result = fixture(&mut worker, owner, root, mode).await;
        worker.shutdown().await?;
        result?;
    }
    Ok(())
}
async fn fixture(
    worker: &mut ChildBackendClient,
    owner: &TursoStorageClient,
    root: &Path,
    mode: &str,
) -> Result<()> {
    let mut fixture = SimulatorProfile::new(ProtocolId::OpcUa, "127.0.0.1:0");
    let mut point = SimulatorDataPoint::new(
        "counter",
        "",
        "Counter",
        "counter",
        "uint32",
        DataValue::Unsigned(17),
        SimulatorPointAccess::ReadWrite,
    );
    if mode == "notifications" {
        point.simulation = SimulationRule::Sequence {
            interval_ms: 100,
            values: vec!["17".into(), "18".into()],
            repeat: true,
        };
    }
    fixture.points.push(point);
    fixture.points.push(SimulatorDataPoint::new(
        "ready",
        "",
        "Ready",
        "ready",
        "bool",
        DataValue::Boolean(true),
        SimulatorPointAccess::ReadOnly,
    ));
    fixture.points.push(SimulatorDataPoint::new(
        "large",
        "",
        "Large",
        "large",
        "string",
        DataValue::List((0..70).map(|_| DataValue::Text("x".repeat(1024))).collect()),
        SimulatorPointAccess::ReadOnly,
    ));
    let BackendResult::SimulatorStarted(info) = worker
        .request(BackendCommand::StartConfiguredSimulator { profile: fixture })
        .await?
    else {
        return Err("Missing OPC UA service".into());
    };
    if mode == "notifications" {
        let BackendResult::SimulationSnapshot(snapshot) = worker
            .request(BackendCommand::GetSimulationSnapshot {
                simulator_id: info.id.clone(),
            })
            .await?
        else {
            return Err("Missing simulator snapshot".into());
        };
        let BackendResult::SimulationControlled(control) = worker
            .request(BackendCommand::ControlSimulation {
                simulator_id: info.id.clone(),
                control: SimulationControl {
                    instance_id: snapshot.instance_id,
                    revision: snapshot.revision,
                    action: SimulationAction::Start,
                    point_ids: vec!["counter".into()],
                },
            })
            .await?
        else {
            return Err("Missing simulation acknowledgement".into());
        };
        assert!(control.failures.is_empty());
    }
    let result = run(owner, root, mode, &info).await;
    worker
        .request(BackendCommand::StopSimulator {
            simulator_id: info.id,
        })
        .await?;
    drop(tokio::net::TcpListener::bind(info.endpoint.authority()).await?);
    result
}
async fn run(
    owner: &TursoStorageClient,
    root: &Path,
    mode: &str,
    info: &SimulatorInfo,
) -> Result<()> {
    let workspace =
        DesktopWorkspace::create(Arc::new(owner.clone()), format!("OPC UA {mode}")).await?;
    let collection = workspace
        .create_collection(None, "Industrial checks".into())
        .await?
        .value
        .id;
    let namespace = &info.endpoint.options["namespace_index"];
    let monitored = matches!(
        mode,
        "notifications" | "bad-monitored-node" | "unchanged" | "cancel"
    );
    let nodes = match mode {
        "bad-node" | "bad-monitored-node" => vec![format!("ns={namespace};s=missing")],
        "truncated" => vec![format!("ns={namespace};s=large")],
        _ => vec![
            format!("ns={namespace};s=counter"),
            format!("ns={namespace};s=ready"),
        ],
    };
    let input = OpcUaDefinition {
        host: info.endpoint.host.clone(),
        port: info.endpoint.port,
        endpoint_path: info.endpoint.options["path"].clone(),
        timeout_ms: 8000,
        nodes,
        publishing_ms: 100,
        ..Default::default()
    };
    let action = if monitored {
        StepAction::OpcUaNotifications { observations: 3 }
    } else {
        StepAction::IndustrialRead
    };
    let profile = ScenarioProfile {
        version: 1,
        id: RunProfileId::new(),
        name: format!("OPC UA {mode}"),
        collection,
        environment: None,
        options: RunOptions {
            iterations: if mode == "read" { 2 } else { 1 },
            timeout_ms: if mode == "unchanged" { 2500 } else { 10000 },
            ..Default::default()
        },
        steps: vec![ScenarioStep {
            id: StepId::new(),
            name: "Validate OPC UA values".into(),
            source: ScenarioSource::OpcUa(input),
            action,
            bindings: vec![],
            rules: StepRules {
                assertions: vec![Assertion::Equals {
                    pointer: "/values/1/value".into(),
                    value: (mode != "failed-check").into(),
                }],
                extractors: vec![],
            },
        }],
    };
    workspace.save_scenario(profile.clone(), None, None).await?;
    let mut captured = workspace.capture_scenario(profile, None).await?;
    let preparation = rustman_application::preparation::PreparationOptions::default();
    captured
        .plan_mut()
        .bind_inputs(Default::default(), &preparation.authentication, false)?;
    let executor = rustman_runner_host::executor(
        rustman_runner_host::grpc_service(),
        Arc::new(rustman_infrastructure::script::ScriptWorkerClient::installed()),
        preparation,
    );
    let token = CancellationToken::new();
    let cancel = token.clone();
    let stop = mode == "cancel";
    let task = tokio::spawn(async move {
        if stop {
            tokio::time::sleep(Duration::from_millis(1500)).await;
            cancel.cancel();
        }
    });
    let id = ExecutionId::new();
    let (progress, _) = tokio::sync::watch::channel(RunProgress {
        id,
        total: captured.total(),
        completed: 0,
        active: None,
    });
    let report = captured.run(id, 1, &executor, token, progress).await;
    task.await?;
    let expected = match mode {
        "read" | "notifications" => StepStatus::Passed,
        "unchanged" => StepStatus::TimedOut,
        "cancel" => StepStatus::Canceled,
        _ => StepStatus::Failed,
    };
    assert_eq!(
        report.report.results[0].status, expected,
        "{mode}: {:?}",
        report.report
    );
    if expected == StepStatus::Passed {
        assert_eq!(report.report.status, RunStatus::Completed);
        assert_eq!(
            report.report.results[0].passed_tests,
            if monitored { 3 } else { 1 }
        );
    }
    if mode == "truncated" {
        assert_eq!(
            report.report.results[0].detail,
            "Invalid or incomplete industrial value/configuration"
        );
    }
    report.validate()?;
    workspace.scenario_reports().save(&report).await?;
    tokio::fs::write(root.join(format!("{mode}.json")), report.export()?).await?;
    Ok(())
}
