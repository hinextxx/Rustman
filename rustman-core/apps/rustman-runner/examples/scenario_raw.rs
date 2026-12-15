//! Bounded raw replies with real services and explicit fragmentation/peer fault fixtures.
use rustman_application::{
    desktop_workspace::DesktopWorkspace,
    domain::{
        request::{ProtocolDefinition, RequestDefinition, SocketDraft, SocketEncoding},
        runner_rules::{Assertion, StepRules},
        scenario::{ReplyBoundary, ScenarioProfile, ScenarioSource, ScenarioStep, StepAction},
        ExecutionId, RunProfileId, StepId,
    },
    runner::{RunOptions, RunProgress, RunStatus, StepStatus},
};
use rustman_infrastructure::storage::{StorageLimits, TursoStorageClient};
use rustman_simulator_api::{SimulatorKind, SimulatorProfile};
use std::{
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, UdpSocket},
};
use tokio_util::{sync::CancellationToken, task::AbortOnDropHandle};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
#[tokio::main]
async fn main() -> Result<()> {
    tokio::time::timeout(Duration::from_secs(60), qualify()).await?
}
async fn qualify() -> Result<()> {
    let root = PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?)
        .join("scenario-raw")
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
    println!("PASS: TCP/UDP real service bytes, split/coalesced frames, wrong peers, incomplete frames, receive limits, deadline, Stop and port release; {}",root.display());
    Ok(())
}
async fn exercise(owner: &TursoStorageClient, root: &Path) -> Result<()> {
    for udp in [false, true] {
        let services = rustman_runner_host::local_fixtures();
        let instance = services
            .start(SimulatorProfile::loopback(if udp {
                SimulatorKind::Udp
            } else {
                SimulatorKind::Tcp
            }))
            .await?;
        let outcome = run(owner, root, udp, instance.bound_address, "binary").await;
        services.shutdown().await?;
        outcome?;
        if udp {
            drop(UdpSocket::bind(instance.bound_address).await?);
        } else {
            drop(TcpListener::bind(instance.bound_address).await?);
        }
    }
    for mode in [
        "split",
        "coalesced",
        "incomplete",
        "overflow",
        "business-fail",
        "deadline",
        "cancel",
    ] {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let address = listener.local_addr()?;
        let server = AbortOnDropHandle::new(tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await?;
            let mut command = [0; 4];
            stream.read_exact(&mut command).await?;
            assert_eq!(command, [0, 255, 128, 10]);
            match mode {
                "split" => {
                    stream.write_all(b"{\"ok\":").await?;
                    tokio::time::sleep(Duration::from_millis(25)).await;
                    stream.write_all(b"true}\n").await?;
                }
                "coalesced" => {
                    stream
                        .write_all(b"{\"ok\":true}\nignored second frame\n")
                        .await?
                }
                "incomplete" => {
                    stream.write_all(b"{\"ok\":true}").await?;
                    return Ok::<_, std::io::Error>(());
                }
                "overflow" => stream.write_all(&[b'x'; 128]).await?,
                "business-fail" => stream.write_all(b"{\"ok\":false}\n").await?,
                _ => {}
            }
            let mut one = [0];
            let count = stream.read(&mut one).await?;
            assert_eq!(count, 0, "isolated client closes; no replay");
            Ok(())
        }));
        let outcome = run(owner, root, false, address, mode).await;
        server.await??;
        drop(TcpListener::bind(address).await?);
        outcome?;
    }
    for mode in ["wrong-peer", "wrong-only"] {
        let socket = UdpSocket::bind("127.0.0.1:0").await?;
        let address = socket.local_addr()?;
        let server = AbortOnDropHandle::new(tokio::spawn(async move {
            let mut bytes = [0; 32];
            let (_, peer) = socket.recv_from(&mut bytes).await?;
            let stranger = UdpSocket::bind("127.0.0.1:0").await?;
            stranger.send_to(&[0, 255, 128, 10], peer).await?;
            if mode == "wrong-peer" {
                tokio::time::sleep(Duration::from_millis(25)).await;
                socket.send_to(&[0, 255, 128, 10], peer).await?;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
            Ok::<_, std::io::Error>(())
        }));
        let outcome = run(owner, root, true, address, mode).await;
        server.await??;
        drop(UdpSocket::bind(address).await?);
        outcome?;
    }
    Ok(())
}
async fn run(
    owner: &TursoStorageClient,
    root: &Path,
    udp: bool,
    address: SocketAddr,
    mode: &'static str,
) -> Result<()> {
    let mut workspace =
        DesktopWorkspace::create(Arc::new(owner.clone()), format!("Raw {udp} {mode}")).await?;
    let collection = workspace
        .create_collection(None, "Replies".into())
        .await?
        .value
        .id;
    let input = SocketDraft {
        address: address.to_string(),
        payload: "00 ff 80 0a".into(),
        encoding: SocketEncoding::Hex,
        ..Default::default()
    };
    let request = workspace
        .create_definition(RequestDefinition::new(
            "Raw peer",
            if udp {
                ProtocolDefinition::Udp(input)
            } else {
                ProtocolDefinition::Tcp(input)
            },
        ))
        .await?;
    workspace.save_request(request, Some(collection)).await?;
    let boundary = if mode == "binary" {
        ReplyBoundary::Bytes { count: 4 }
    } else {
        ReplyBoundary::Delimiter {
            bytes: vec![10],
            max_bytes: 64,
        }
    };
    let action = if udp {
        StepAction::UdpExchange
    } else {
        StepAction::TcpExchange { reply: boundary }
    };
    let rules = StepRules {
        assertions: vec![if mode == "binary" || udp {
            Assertion::Bytes {
                value: vec![0, 255, 128, 10],
                offset: None,
            }
        } else {
            Assertion::Equals {
                pointer: "/ok".into(),
                value: true.into(),
            }
        }],
        extractors: vec![],
    };
    let profile = ScenarioProfile {
        version: 1,
        id: RunProfileId::new(),
        name: format!("Raw {udp} {mode}"),
        collection,
        environment: None,
        options: RunOptions {
            iterations: if mode == "binary" { 2 } else { 1 },
            timeout_ms: if matches!(mode, "deadline" | "wrong-only") {
                200
            } else {
                2000
            },
            ..Default::default()
        },
        steps: vec![ScenarioStep {
            id: StepId::new(),
            name: "Receive one reply".into(),
            source: ScenarioSource::SavedRequest(request),
            action,
            bindings: vec![],
            rules,
        }],
    };
    workspace.save_scenario(profile.clone(), None, None).await?;
    let mut captured = workspace.capture_scenario(profile, None).await?;
    let preparation = rustman_application::preparation::PreparationOptions::default();
    captured
        .plan_mut()
        .bind_inputs(Default::default(), &preparation.authentication, false)?;
    let grpc = rustman_runner_host::grpc_service();
    let executor = rustman_runner_host::executor(
        grpc.clone(),
        Arc::new(rustman_infrastructure::script::ScriptWorkerClient::installed()),
        preparation,
    );
    let cancel = CancellationToken::new();
    let token = cancel.clone();
    let task = tokio::spawn(async move {
        if mode == "cancel" {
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
    let expected = match mode {
        "binary" | "split" | "coalesced" | "wrong-peer" => StepStatus::Passed,
        "deadline" | "wrong-only" => StepStatus::TimedOut,
        "cancel" => StepStatus::Canceled,
        _ => StepStatus::Failed,
    };
    assert_eq!(
        report.report.results[0].status, expected,
        "{udp} {mode}: {:?}",
        report.report
    );
    if expected == StepStatus::Passed {
        assert_eq!(report.report.status, RunStatus::Completed);
    }
    report.validate()?;
    workspace.scenario_reports().save(&report).await?;
    tokio::fs::write(root.join(format!("{udp}-{mode}.json")), report.export()?).await?;
    grpc.shutdown().await?;
    Ok(())
}
