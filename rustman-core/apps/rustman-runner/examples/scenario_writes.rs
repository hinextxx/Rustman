//! Explicit industrial write permission and real single-write/readback qualification.
use rustman_application::{
    desktop_workspace::DesktopWorkspace,
    domain::{
        request::IndustrialDefinition,
        runner_rules::{Assertion, StepRules},
        scenario::{ScenarioProfile, ScenarioSource, ScenarioStep, StepAction},
        ExecutionId, RunProfileId, StepId,
    },
    runner::{RunOptions, RunProgress, StepStatus},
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
        .join("scenario-writes")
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
    println!("PASS: unapproved/stale/recaptured write captures send nothing; explicit single write/readback, readonly-area and server point-access rejection, business failure, readback failure, deadline and Stop; {}",root.display());
    Ok(())
}
async fn exercise(owner: &TursoStorageClient, root: &Path) -> Result<()> {
    for mode in [
        "unapproved",
        "stale",
        "recaptured",
        "pass",
        "coil",
        "invalid",
        "readonly-area",
        "readonly-metadata",
        "exception",
        "business-fail",
        "readback-fail",
        "deadline",
        "cancel",
    ] {
        let mut service = ChildBackendClient::spawn(std::env::var("RUSTMAN_IOTD_PATH")?)?;
        let mut fixture = SimulatorProfile::new(ProtocolId::ModbusTcp, "127.0.0.1:0");
        let mut device = SimulatorDevice::new("1", "Unit 1");
        device
            .options
            .insert("unit_id".into(), DataValue::Unsigned(1));
        fixture.devices.push(device);
        fixture.points.push(SimulatorDataPoint::new(
            "value",
            "1",
            "Value",
            if mode == "coil" {
                "coil:10"
            } else {
                "holding:10"
            },
            if mode == "coil" { "bool" } else { "uint16" },
            if mode == "coil" {
                DataValue::Boolean(false)
            } else {
                DataValue::Unsigned(5)
            },
            if mode == "readonly-metadata" {
                SimulatorPointAccess::ReadOnly
            } else {
                SimulatorPointAccess::ReadWrite
            },
        ));
        if matches!(mode, "deadline" | "cancel") {
            fixture
                .options
                .insert("response_delay_ms".into(), DataValue::Unsigned(1500));
        }
        if mode == "exception" {fixture.options.insert("reject_every".into(),DataValue::Unsigned(1));}
        if mode == "readback-fail" {
            fixture
                .options
                .insert("reject_every".into(), DataValue::Unsigned(2));
        }
        let BackendResult::SimulatorStarted(info) = service
            .request(BackendCommand::StartConfiguredSimulator { profile: fixture })
            .await?
        else {
            return Err("Missing simulator".into());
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
            return Err("Missing events".into());
        };
        let requests = events
            .iter()
            .filter(|e| e.kind == SimulatorEventKind::Request)
            .collect::<Vec<_>>();
        let zero = matches!(mode, "unapproved" | "stale" | "recaptured" | "invalid" | "readonly-area");
        assert_eq!(
            requests
                .iter()
                .filter(|e| e.operation == Some(OperationKind::Write))
                .count(),
            usize::from(!zero),
            "{mode}: no repeated write"
        );
        assert_eq!(
            requests.len(),
            if zero {
                0
            } else if matches!(mode, "exception" | "deadline" | "cancel" | "readonly-metadata") {
                1
            } else {
                2
            },
            "{mode}: one readback only"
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
    mode: &'static str,
    info: &SimulatorInfo,
) -> Result<()> {
    let workspace =
        DesktopWorkspace::create(Arc::new(owner.clone()), format!("Writes {mode}")).await?;
    let collection = workspace
        .create_collection(None, "Explicit writes".into())
        .await?
        .value
        .id;
    let mut input = IndustrialDefinition {
        host: info.endpoint.host.clone(),
        port: info.endpoint.port,
        ..Default::default()
    };
    input.point.target = if mode == "readonly-area" {"input:10"} else if mode == "coil" {
        "coil:10"
    } else {
        "holding:10"
    }
    .into();
    if mode == "coil" {
        input.point.data_type = "bool".into();
    }
    let value = if mode == "invalid" {
        "[65536]"
    } else if mode == "coil" {
        "[true]"
    } else {
        "[42]"
    };
    let profile = ScenarioProfile {
        version: 1,
        id: RunProfileId::new(),
        name: format!("Writes {mode}"),
        collection,
        environment: None,
        options: RunOptions {
            timeout_ms: if mode == "deadline" { 300 } else { 5000 },
            ..Default::default()
        },
        steps: vec![ScenarioStep {
            id: StepId::new(),
            name: "Write then read back".into(),
            source: ScenarioSource::ModbusRead(input),
            action: StepAction::ModbusWriteReadback {
                value: value.into(),
            },
            bindings: vec![],
            rules: StepRules {
                assertions: vec![Assertion::Equals {
                    pointer: "/raw/0".into(),
                    value: if mode == "coil" {
                        true.into()
                    } else if mode == "business-fail" {
                        999.into()
                    } else {
                        42.into()
                    },
                }],
                extractors: vec![],
            },
        }],
    };
    workspace.save_scenario(profile.clone(), None, None).await?;
    let mut invalid = profile.clone();
    invalid.options.iterations = 2;
    assert!(invalid.validate().is_err());
    let mut captured = workspace.capture_scenario(profile.clone(), None).await?;
    let preparation = rustman_application::preparation::PreparationOptions::default();
    captured
        .plan_mut()
        .bind_inputs(Default::default(), &preparation.authentication, false)?;
    if mode == "stale" {
        let mut review = profile.clone();
        review.name = "Changed since review".into();
        assert!(captured.authorize_industrial_writes(&review).is_err());
    } else if mode != "unapproved" {
        captured.authorize_industrial_writes(&profile)?;
    }
    if mode == "recaptured" {
        captured = workspace.capture_scenario(profile.clone(), None).await?;
        captured.plan_mut().bind_inputs(Default::default(), &preparation.authentication, false)?;
    }
    let executor = rustman_runner_host::executor(
        rustman_runner_host::grpc_service(),
        Arc::new(rustman_infrastructure::script::ScriptWorkerClient::installed()),
        preparation,
    );
    let cancel = CancellationToken::new();
    let token = cancel.clone();
    let task = tokio::spawn(async move {
        if mode == "cancel" {
            tokio::time::sleep(Duration::from_millis(300)).await;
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
    let expected = match mode {
        "pass" | "coil" => StepStatus::Passed,
        "deadline" => StepStatus::TimedOut,
        "cancel" => StepStatus::Canceled,
        _ => StepStatus::Failed,
    };
    assert_eq!(
        report.report.results[0].status, expected,
        "{mode}: {:?}",
        report.report
    );
    if matches!(mode, "deadline" | "cancel") {
        assert!(report.report.results[0].detail.contains("unknown"));
    }
    report.validate()?;
    workspace.scenario_reports().save(&report).await?;
    tokio::fs::write(root.join(format!("{mode}.json")), report.export()?).await?;
    Ok(())
}
