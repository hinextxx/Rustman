//! Real worker-backed Modbus reads, no interactive session or service coupling.
#[path="support/portable_example.rs"]
mod portable_example;
use rustman_application::{
    desktop_workspace::DesktopWorkspace,
    domain::{
        request::IndustrialDefinition,
        runner_rules::{Assertion, Extractor, StepRules},
        scenario::{ScenarioProfile, ScenarioSource, ScenarioStep, StepAction},
        ExecutionId, RunProfileId, StepId,
    },
    runner::{RunOptions, RunProgress, RunStatus, StepStatus},
};
use rustman_infrastructure::storage::{StorageLimits, TursoStorageClient};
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
    tokio::time::timeout(Duration::from_secs(90), qualify()).await?
}
async fn qualify() -> Result<()> {
    let root = PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?)
        .join("scenario-modbus")
        .join(ExecutionId::new().to_string());
    tokio::fs::create_dir_all(&root).await?;
    let owner = TursoStorageClient::connect(
        &PathBuf::from(std::env::var("CARGO_TARGET_DIR")?).join("debug/rustman-storaged"),
        &root.join("workspace.db"),
        StorageLimits::default(),
    )
    .await?;
    let outcome = exercise(&owner, &root).await;
    owner.close().await;
    outcome?;
    println!("PASS: isolated industrial scenario source, real Modbus typed reads/scaling, unit/address failure, exceptions, timeout, Stop, no retries/writes and worker/service cleanup; {}",root.display());
    Ok(())
}
async fn exercise(owner: &TursoStorageClient, root: &Path) -> Result<()> {
    for mode in [
        "typed",
        "failed-check",
        "bad-unit",
        "bad-address",
        "exception",
        "deadline",
        "cancel",
    ] {
        let mut service = ChildBackendClient::spawn(std::env::var("RUSTMAN_IOTD_PATH")?)?;
        let outcome = fixture(&mut service, owner, root, mode).await;
        service.shutdown().await?;
        outcome?;
    }
    Ok(())
}
async fn fixture(
    service: &mut ChildBackendClient,
    owner: &TursoStorageClient,
    root: &Path,
    mode: &str,
) -> Result<()> {
    let mut fixture = SimulatorProfile::new(ProtocolId::ModbusTcp, "127.0.0.1:0");
    let mut device = SimulatorDevice::new("1", "Unit 1");
    device
        .options
        .insert("unit_id".into(), DataValue::Unsigned(1));
    fixture.devices.push(device);
    for (id, target, kind, value) in [
        (
            "counter",
            "holding:100",
            "uint32",
            DataValue::Unsigned(0x12345678),
        ),
        ("temp", "input:12", "int16", DataValue::Signed(-20)),
        ("on", "coil:3", "bool", DataValue::Boolean(true)),
        ("ready", "discrete:4", "bool", DataValue::Boolean(false)),
    ] {
        fixture.points.push(SimulatorDataPoint::new(
            id,
            "1",
            id,
            target,
            kind,
            value,
            SimulatorPointAccess::ReadOnly,
        ));
    }
    if matches!(mode, "deadline" | "cancel") {
        fixture
            .options
            .insert("response_delay_ms".into(), DataValue::Unsigned(1500));
    }
    if mode == "exception" {
        fixture
            .options
            .insert("reject_every".into(), DataValue::Unsigned(1));
    }
    if mode == "typed" {
        tokio::fs::create_dir_all(root.join("examples")).await?;
        tokio::fs::write(root.join("examples/modbus-tcp.service.json"), serde_json::to_string_pretty(&fixture)?).await?;
    }
    let BackendResult::SimulatorStarted(info) = service
        .request(BackendCommand::StartConfiguredSimulator { profile: fixture })
        .await?
    else {
        return Err("Missing service".into());
    };
    let outcome = run(owner, root, mode, &info).await;
    let BackendResult::SimulatorEvents(events) = service
        .request(BackendCommand::ListSimulatorEvents {
            simulator_id: info.id.clone(),
            after_sequence: 0,
            limit: 100,
        })
        .await?
    else {
        return Err("Missing service events".into());
    };
    assert!(events
        .iter()
        .all(|e| e.operation != Some(OperationKind::Write)));
    let requests = events
        .iter()
        .filter(|e| e.kind == SimulatorEventKind::Request)
        .count();
    assert_eq!(
        requests,
        if mode == "typed" {
            8
        } else if mode == "bad-address" {
            0
        } else {
            1
        },
        "Unexpected retry or missing request: {mode}"
    );
    service
        .request(BackendCommand::StopSimulator {
            simulator_id: info.id,
        })
        .await?;
    drop(tokio::net::TcpListener::bind(info.endpoint.authority()).await?);
    outcome
}
async fn run(
    owner: &TursoStorageClient,
    root: &Path,
    mode: &str,
    info: &SimulatorInfo,
) -> Result<()> {
    let workspace =
        DesktopWorkspace::create(Arc::new(owner.clone()), format!("Industrial {mode}")).await?;
    let collection = workspace
        .create_collection(None, "Read-only qualification".into())
        .await?
        .value
        .id;
    let configurations = if mode == "typed" {
        vec![
            (
                "holding:100",
                "uint32",
                "1",
                "0",
                serde_json::json!(0x12345678u32),
            ),
            ("input:12", "int16", "0.1", "3", serde_json::json!(1.0)),
            ("coil:3", "bool", "1", "0", true.into()),
            ("discrete:4", "bool", "1", "0", false.into()),
        ]
    } else {
        vec![(
            if mode == "bad-address" {
                "holding:65536"
            } else {
                "holding:100"
            },
            "uint32",
            "1",
            "0",
            serde_json::json!(if mode == "failed-check" {
                1u32
            } else {
                0x12345678u32
            }),
        )]
    };
    let profile = ScenarioProfile {
        version: 1,
        id: RunProfileId::new(),
        name: format!("Modbus {mode}"),
        collection,
        environment: None,
        options: RunOptions {
            iterations: if mode == "typed" { 2 } else { 1 },
            timeout_ms: if mode == "deadline" { 250 } else { 5000 },
            ..Default::default()
        },
        steps: configurations
            .into_iter()
            .map(|(target, kind, scale, offset, value)| {
                let mut input = IndustrialDefinition {
                    host: info.endpoint.host.clone(),
                    port: info.endpoint.port,
                    ..Default::default()
                };
                input.point.target = target.into();
                input.point.data_type = kind.into();
                input.point.scale = scale.into();
                input.point.offset = offset.into();
                input.point.unit = if mode == "bad-unit" { 2 } else { 1 };
                ScenarioStep {
                    id: StepId::new(),
                    name: format!("Read {kind}"),
                    source: ScenarioSource::ModbusRead(input),
                    action: StepAction::IndustrialRead,
                    bindings: vec![],
                    rules: StepRules {
                        assertions: vec![Assertion::Equals {
                            pointer: "/value/0".into(),
                            value,
                        }],
                        extractors: vec![Extractor {
                            pointer: "/value/0".into(),
                            variable: "last_reading".into(),
                        }],
                    },
                }
            })
            .collect(),
    };
    workspace.save_scenario(profile.clone(), None, None).await?;
    let loaded = DesktopWorkspace::load(workspace.workspace_id(), Arc::new(owner.clone())).await?;
    assert_eq!(
        loaded.scenario_repository().list().await?.profiles[0],
        profile
    );
    let (mut captured, runtime_inputs) = if mode == "typed" {
        portable_example::capture(owner, &loaded, profile, root, "modbus-tcp-read").await?
    } else { (loaded.capture_scenario(profile, None).await?, Default::default()) };
    let preparation = rustman_application::preparation::PreparationOptions::default();
    captured
        .plan_mut()
        .bind_inputs(runtime_inputs, &preparation.authentication, false)?;
    let executor = rustman_runner_host::executor(
        rustman_runner_host::grpc_service(),
        Arc::new(rustman_infrastructure::script::ScriptWorkerClient::installed()),
        preparation,
    );
    let token = CancellationToken::new();
    let cancel = token.clone();
    let interrupt = mode == "cancel";
    let task = tokio::spawn(async move {
        if interrupt {
            tokio::time::sleep(Duration::from_millis(300)).await;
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
        "typed" => StepStatus::Passed,
        "deadline" => StepStatus::TimedOut,
        "cancel" => StepStatus::Canceled,
        _ => StepStatus::Failed,
    };
    assert_eq!(
        report.report.results[0].status, expected,
        "{mode}: {:?}",
        report.report
    );
    if mode == "typed" {
        assert_eq!(report.report.status, RunStatus::Completed);
        assert!(report.report.results.iter().all(|r| r.passed_tests == 1));
    }
    assert!(report.steps.iter().all(|s| s.request_id.is_none()));
    report.validate()?;
    let report_workspace = DesktopWorkspace::load(report.report.workspace, Arc::new(owner.clone())).await?;
    report_workspace.scenario_reports().save(&report).await?;
    tokio::fs::write(root.join(format!("{mode}.json")), report.export()?).await?;
    Ok(())
}
