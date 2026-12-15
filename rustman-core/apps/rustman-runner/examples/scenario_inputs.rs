//! Finite serial and gRPC input scenarios; no unit-test harness or physical devices.
use rustman_application::protocol::grpc::GrpcConnection;
use rustman_application::{
    desktop_workspace::DesktopWorkspace,
    domain::{
        request::{
            GrpcDefinition, ProtocolDefinition, RequestDefinition, SerialDraft, SocketEncoding,
        },
        runner_rules::{Assertion, StepRules},
        scenario::{ReplyBoundary, ScenarioProfile, ScenarioSource, ScenarioStep, StepAction},
        ExecutionId, RunProfileId, StepId,
    },
    runner::{RunOptions, RunProgress, RunStatus, StepStatus},
};
use rustman_infrastructure::storage::{StorageLimits, TursoStorageClient};
use rustman_simulator_api::{SimulatorConfig, SimulatorKind, SimulatorProfile};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_util::{sync::CancellationToken, task::AbortOnDropHandle};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
#[tokio::main]
async fn main() -> Result<()> {
    tokio::time::timeout(Duration::from_secs(90), qualify()).await?
}
async fn qualify() -> Result<()> {
    let root = PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?)
        .join("scenario-inputs")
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
    println!("PASS: socat serial bytes/framing/deadline/Stop/reopen; real gRPC client and bidi input streams, backpressure, half-close, invalid inputs, failure and cancellation; {}",root.display());
    Ok(())
}
async fn exercise(owner: &TursoStorageClient, root: &Path) -> Result<()> {
    for mode in [
        "serial-pass",
        "serial-deadline",
        "serial-cancel",
        "serial-business-fail",
    ] {
        let pair = rustman_serial::test_support::SocatPair::spawn();
        let mut peer = rustman_serial::open(&pair.config(true))?;
        let server = AbortOnDropHandle::new(tokio::spawn(async move {
            let mut bytes = [0; 4];
            peer.read_exact(&mut bytes).await?;
            assert_eq!(bytes, [0, 255, 128, 10]);
            if mode == "serial-pass" {
                peer.write_all(&bytes[..2]).await?;
                tokio::time::sleep(Duration::from_millis(20)).await;
                peer.write_all(&bytes[2..]).await?;
            }
            if mode == "serial-business-fail" {
                peer.write_all(&[0; 4]).await?;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
            Ok::<_, std::io::Error>(())
        }));
        let definition = ProtocolDefinition::Serial(SerialDraft {
            port: pair.config(false),
            payload: "00 ff 80 0a".into(),
            encoding: SocketEncoding::Hex,
            ..Default::default()
        });
        let outcome = run(
            owner,
            root,
            mode,
            definition,
            StepAction::SerialExchange {
                reply: ReplyBoundary::Bytes { count: 4 },
            },
            Assertion::Bytes {
                value: vec![0, 255, 128, 10],
                offset: None,
            },
            None,
        )
        .await;
        server.await??;
        drop(rustman_serial::open(&pair.config(false))?);
        outcome?;
    }
    for mode in [
        "collect",
        "chat",
        "grpc-business-fail",
        "grpc-invalid",
        "grpc-error",
        "grpc-deadline",
        "grpc-cancel",
        "grpc-short",
    ] {
        let services = rustman_runner_host::local_fixtures();
        let mut profile = SimulatorProfile::loopback(SimulatorKind::Grpc);
        if let SimulatorConfig::Grpc(config) = &mut profile.config {
            if mode == "grpc-error" {
                config.status_code = 7;
            }
            if matches!(mode, "grpc-deadline" | "grpc-cancel") {
                config.delay_ms = 1000;
            }
        }
        let instance = services.start(profile).await?;
        let grpc = rustman_runner_host::grpc_service();
        let schema = grpc
            .discover(GrpcConnection {
                endpoint: format!("http://{}", instance.bound_address),
                metadata: vec![],
                timeout_ms: 5000,
                security: Default::default(),
            })
            .await?;
        let bidi = mode == "chat" || mode == "grpc-short";
        let count = if mode == "collect" || mode == "chat" {
            40
        } else {
            3
        };
        let input = GrpcDefinition {
            endpoint: format!("http://{}", instance.bound_address),
            method: format!(
                "/rustman.inspection.Inspection/{}",
                if bidi { "Chat" } else { "Collect" }
            ),
            message: r#"{"text":"sensitive","sequence":1}"#.into(),
            descriptors: schema.descriptors,
            ..Default::default()
        };
        let mut messages = (1..count)
            .map(|_| r#"{"text":"sensitive","sequence":1}"#.to_string())
            .collect::<Vec<_>>();
        if mode == "grpc-invalid" {
            messages[0] = r#"{"sequence":"not-a-number"}"#.into();
        }
        let action = StepAction::GrpcInputStream {
            messages,
            responses: if mode == "grpc-short" {
                5
            } else if bidi {
                count
            } else {
                1
            },
        };
        let assertion = Assertion::Equals {
            pointer: "/sequence".into(),
            value: if mode == "grpc-business-fail" {
                999
            } else if bidi {
                1
            } else {
                count
            }
            .into(),
        };
        let outcome = run(
            owner,
            root,
            mode,
            ProtocolDefinition::Grpc(input),
            action,
            assertion,
            Some(grpc.clone()),
        )
        .await;
        grpc.shutdown().await?;
        services.shutdown().await?;
        drop(tokio::net::TcpListener::bind(instance.bound_address).await?);
        outcome?;
    }
    Ok(())
}
#[allow(clippy::too_many_arguments)]
async fn run(
    owner: &TursoStorageClient,
    root: &Path,
    mode: &'static str,
    protocol: ProtocolDefinition,
    action: StepAction,
    assertion: Assertion,
    grpc: Option<rustman_application::grpc::GrpcService>,
) -> Result<()> {
    let grpc = grpc.unwrap_or_else(rustman_runner_host::grpc_service);
    let mut workspace = DesktopWorkspace::create(Arc::new(owner.clone()), mode.into()).await?;
    let collection = workspace
        .create_collection(None, "Finite inputs".into())
        .await?
        .value
        .id;
    let request = workspace
        .create_definition(RequestDefinition::new("Finite input", protocol))
        .await?;
    workspace.save_request(request, Some(collection)).await?;
    let profile = ScenarioProfile {
        version: 1,
        id: RunProfileId::new(),
        name: mode.into(),
        collection,
        environment: None,
        options: RunOptions {
            timeout_ms: if mode.ends_with("deadline") {
                200
            } else {
                5000
            },
            ..Default::default()
        },
        steps: vec![ScenarioStep {
            id: StepId::new(),
            name: "Finite input".into(),
            source: ScenarioSource::SavedRequest(request),
            action,
            bindings: vec![],
            rules: StepRules {
                assertions: vec![assertion],
                extractors: vec![],
            },
        }],
    };
    workspace
        .save_scenario(profile.clone(), None, Some(&grpc))
        .await?;
    let mut captured = workspace.capture_scenario(profile, Some(&grpc)).await?;
    let preparation = rustman_application::preparation::PreparationOptions::default();
    captured
        .plan_mut()
        .bind_inputs(Default::default(), &preparation.authentication, false)?;
    let executor = rustman_runner_host::executor(
        grpc.clone(),
        Arc::new(rustman_infrastructure::script::ScriptWorkerClient::installed()),
        preparation,
    );
    let cancel = CancellationToken::new();
    let token = cancel.clone();
    let task = tokio::spawn(async move {
        if mode.ends_with("cancel") {
            tokio::time::sleep(Duration::from_millis(150)).await;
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
    let expected = if mode.ends_with("cancel") {
        StepStatus::Canceled
    } else if mode.ends_with("deadline") {
        StepStatus::TimedOut
    } else if matches!(mode, "serial-pass" | "collect" | "chat") {
        StepStatus::Passed
    } else {
        StepStatus::Failed
    };
    assert_eq!(
        report.report.results[0].status, expected,
        "{mode}: {:?}",
        report.report
    );
    if expected == StepStatus::Passed {
        assert_eq!(report.report.status, RunStatus::Completed);
    }
    if mode == "grpc-invalid" {
        assert_eq!(
            report.report.results[0].detail,
            "Invalid or oversized gRPC input sequence; no call started"
        );
    }
    if mode == "collect" {
        assert_eq!(report.report.results[0].grpc_status, Some(0));
    }
    report.validate()?;
    workspace.scenario_reports().save(&report).await?;
    let text = report.export()?;
    assert!(!text.contains("sensitive"));
    tokio::fs::write(root.join(format!("{mode}.json")), text).await?;
    grpc.shutdown().await?;
    Ok(())
}
