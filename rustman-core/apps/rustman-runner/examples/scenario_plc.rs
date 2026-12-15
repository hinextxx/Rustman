//! Individually qualified scalar PLC reads through the existing isolated worker.
use rustman_application::{
    desktop_workspace::DesktopWorkspace,
    domain::{
        request::{PlcProtocol, PlcReadDefinition},
        runner_rules::{Assertion, StepRules},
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
        .join("scenario-plc")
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
    println!("PASS: isolated S7/FINS/MC/EtherNet-IP scalar reads, repeated iterations, business failure, malformed target, deadline/Stop and no writes; {}",root.display());
    Ok(())
}
async fn exercise(owner: &TursoStorageClient, root: &Path) -> Result<()> {
    for (protocol, source, target, kind) in [
        (
            ProtocolId::SiemensS7,
            PlcProtocol::SiemensS7,
            "DB1.DBW2",
            "uint16",
        ),
        (
            ProtocolId::OmronFins,
            PlcProtocol::OmronFins,
            "D100",
            "uint16",
        ),
        (
            ProtocolId::MitsubishiMc,
            PlcProtocol::MitsubishiMc,
            "D100",
            "uint16",
        ),
        (
            ProtocolId::EthernetIp,
            PlcProtocol::EthernetIp,
            "Counter",
            "dint",
        ),
    ] {
        let mut service = ChildBackendClient::spawn(std::env::var("RUSTMAN_IOTD_PATH")?)?;
        let mut fixture = SimulatorProfile::new(protocol.clone(), "127.0.0.1:0");
        fixture.devices.push(SimulatorDevice::new("plc", "PLC"));
        fixture.points.push(SimulatorDataPoint::new(
            "sample",
            "plc",
            "Sample",
            target,
            kind,
            DataValue::Unsigned(42),
            SimulatorPointAccess::ReadOnly,
        ));
        let BackendResult::SimulatorStarted(info) = service
            .request(BackendCommand::StartConfiguredSimulator { profile: fixture })
            .await?
        else {
            return Err("Missing simulator".into());
        };
        let quiet = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let mut outcome = Ok(());
        for mode in ["pass", "business-fail", "invalid", "deadline", "cancel"] {
            let endpoint = if matches!(mode, "deadline" | "cancel") {
                quiet.local_addr()?
            } else {
                info.endpoint.authority().parse()?
            };
            let mut input = PlcReadDefinition {
                protocol: source,
                host: endpoint.ip().to_string(),
                port: endpoint.port(),
                target: if mode == "invalid" { "" } else { target }.into(),
                data_type: kind.into(),
                ..Default::default()
            };
            if source == PlcProtocol::SiemensS7 {
                input.options.insert("slot".into(), "2".into());
            }
            if let Err(error) = run(owner, root, &protocol, mode, input).await {
                outcome = Err(error);
                break;
            }
        }
        let BackendResult::SimulatorEvents(events) = service
            .request(BackendCommand::ListSimulatorEvents {
                simulator_id: info.id.clone(),
                after_sequence: 0,
                limit: 100,
            })
            .await?
        else {
            return Err("Missing events".into());
        };
        assert!(
            !events
                .iter()
                .any(|e| e.operation == Some(OperationKind::Write)),
            "{protocol}: no writes"
        );
        assert_eq!(
            events
                .iter()
                .filter(|e| e.kind == SimulatorEventKind::Request
                    && e.operation == Some(OperationKind::Read))
                .count(),
            3,
            "{protocol}: one read per iteration"
        );
        service
            .request(BackendCommand::StopSimulator {
                simulator_id: info.id,
            })
            .await?;
        service.shutdown().await?;
        drop(tokio::net::TcpListener::bind(info.endpoint.authority()).await?);
        outcome?;
    }
    Ok(())
}
async fn run(
    owner: &TursoStorageClient,
    root: &Path,
    protocol: &ProtocolId,
    mode: &'static str,
    input: PlcReadDefinition,
) -> Result<()> {
    let workspace =
        DesktopWorkspace::create(Arc::new(owner.clone()), format!("{protocol} {mode}")).await?;
    let collection = workspace
        .create_collection(None, "PLC reads".into())
        .await?
        .value
        .id;
    let profile = ScenarioProfile {
        version: 1,
        id: RunProfileId::new(),
        name: format!("{protocol} {mode}"),
        collection,
        environment: None,
        options: RunOptions {
            iterations: if mode == "pass" { 2 } else { 1 },
            timeout_ms: if mode == "deadline" { 250 } else { 5000 },
            ..Default::default()
        },
        steps: vec![ScenarioStep {
            id: StepId::new(),
            name: "Read scalar".into(),
            source: ScenarioSource::PlcRead(input),
            action: StepAction::IndustrialRead,
            bindings: vec![],
            rules: StepRules {
                assertions: vec![Assertion::Equals {
                    pointer: "/value".into(),
                    value: if mode == "business-fail" { 999 } else { 42 }.into(),
                }],
                extractors: vec![],
            },
        }],
    };
    if mode == "invalid" {
        assert!(workspace.capture_scenario(profile, None).await.is_err());
        return Ok(());
    }
    let mut invalid = profile.clone();
    invalid.steps[0].action = StepAction::ModbusWriteReadback {
        value: "[42]".into(),
    };
    assert!(invalid.validate().is_err());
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
    let cancel = CancellationToken::new();
    let token = cancel.clone();
    let task = tokio::spawn(async move {
        if mode == "cancel" {
            tokio::time::sleep(Duration::from_millis(250)).await;
            token.cancel();
        }
    });
    let id = ExecutionId::new();
    let (progress, _) = tokio::sync::watch::channel(RunProgress {
        id,
        total: captured.total(),
        completed: 0,
        active: None,
    });
    let report = captured.run(id, 1, &executor, cancel, progress).await;
    task.await?;
    assert_eq!(
        report.report.results[0].status,
        match mode {
            "pass" => StepStatus::Passed,
            "deadline" => StepStatus::TimedOut,
            "cancel" => StepStatus::Canceled,
            _ => StepStatus::Failed,
        },
        "{protocol} {mode}: {:?}",
        report.report
    );
    if mode == "pass" {
        assert_eq!(report.report.status, RunStatus::Completed);
    }
    report.validate()?;
    workspace.scenario_reports().save(&report).await?;
    tokio::fs::write(
        root.join(format!("{protocol}-{mode}.json")),
        report.export()?,
    )
    .await?;
    Ok(())
}
