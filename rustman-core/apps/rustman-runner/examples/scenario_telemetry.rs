//! Device -> gateway -> SSE qualification; fixture wiring is not a product shortcut.
use axum::{
    extract::State,
    response::{
        sse::{Event, Sse},
        IntoResponse, Response,
    },
    routing::get,
    Json, Router,
};
use rustman_application::{
    desktop_workspace::DesktopWorkspace,
    domain::{
        request::{
            HttpDefinition, IndustrialDefinition, IndustrialInput, ProtocolDefinition,
            RequestDefinition, SseDefinition,
        },
        runner_rules::{Assertion, Extractor, ScalarType, StepRules},
        scenario::{
            EventMatch, ScenarioProfile, ScenarioSource, ScenarioStep, SseListen, StepAction,
        },
        ExecutionId, RunProfileId, StepId,
    },
    runner::{scenario::scopes::Cleanup, RunOptions, RunProgress, RunStatus, StepStatus},
};
use rustman_infrastructure::storage::{StorageLimits, TursoStorageClient};
use rustman_iot_api::*;
use rustman_iot_client::ChildBackendClient;
use std::{
    convert::Infallible,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};
use tokio::{net::TcpListener, sync::broadcast};
use tokio_util::{sync::CancellationToken, task::AbortOnDropHandle};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
#[derive(Clone)]
struct Gateway {
    input: IndustrialDefinition,
    bus: broadcast::Sender<String>,
    mode: &'static str,
    commands: Arc<AtomicUsize>,
    end: CancellationToken,
}
async fn events(State(state): State<Gateway>) -> Response {
    let stream = futures_util::stream::unfold(
        (state.bus.subscribe(), state.end.clone()),
        |(mut receiver, end)| async move {
            let message = tokio::select! {biased; ()=end.cancelled()=>return None,message=receiver.recv()=>message.ok()?};
            Some((
                Ok::<_, Infallible>(Event::default().event("measurement").data(message)),
                (receiver, end),
            ))
        },
    );
    Sse::new(stream).into_response()
}
async fn trigger(State(state): State<Gateway>) -> Response {
    let port = rustman_runner_host::industrial_reads();
    let read = port
        .read(
            IndustrialInput::Modbus(state.input),
            CancellationToken::new(),
        )
        .await;
    let closed = port.finish_step().await;
    let Ok(body) = read else {
        return axum::http::StatusCode::BAD_GATEWAY.into_response();
    };
    if closed.is_err() {
        return axum::http::StatusCode::BAD_GATEWAY.into_response();
    }
    let value: serde_json::Value = serde_json::from_slice(&body).expect("bounded typed reading");
    let reading = value
        .pointer("/value/0")
        .and_then(serde_json::Value::as_u64)
        .expect("uint64 fixture");
    let job = format!(
        "measurement-{}",
        state.commands.fetch_add(1, Ordering::SeqCst)
    );
    state
        .bus
        .send(serde_json::json!({"job":"old-job","reading":reading}).to_string())
        .expect("listener ready before gateway trigger");
    if state.mode != "stale-only" {
        let mapped = if state.mode == "rounded" {
            (reading as f64) as u64
        } else {
            reading
        };
        state
            .bus
            .send(serde_json::json!({"job":job,"reading":mapped}).to_string())
            .expect("active measurement listener");
    }
    Json(serde_json::json!({"job":job})).into_response()
}
#[tokio::main]
async fn main() -> Result<()> {
    tokio::time::timeout(Duration::from_secs(90), qualify()).await?
}
async fn qualify() -> Result<()> {
    let root = PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?)
        .join("scenario-telemetry")
        .join(ExecutionId::new().to_string());
    tokio::fs::create_dir_all(&root).await?;
    let owner = TursoStorageClient::connect(
        &PathBuf::from(std::env::var("CARGO_TARGET_DIR")?).join("debug/rustman-storaged"),
        &root.join("workspace.db"),
        StorageLimits::default(),
    )
    .await?;
    let mut service = ChildBackendClient::spawn(std::env::var("RUSTMAN_IOTD_PATH")?)?;
    let outcome = exercise(&owner, &root, &mut service).await;
    service.shutdown().await?;
    owner.close().await;
    outcome?;
    println!("PASS: independent Modbus reads -> HTTP gateway -> correlated SSE telemetry, exact uint64 values, deliberate rounding rejection, stale-message timeout and cleanup; {}",root.display());
    Ok(())
}
async fn exercise(
    owner: &TursoStorageClient,
    root: &Path,
    service: &mut ChildBackendClient,
) -> Result<()> {
    let mut fixture = SimulatorProfile::new(ProtocolId::ModbusTcp, "127.0.0.1:0");
    let mut device = SimulatorDevice::new("1", "Meter");
    device
        .options
        .insert("unit_id".into(), DataValue::Unsigned(1));
    fixture.devices.push(device);
    fixture.points.push(SimulatorDataPoint::new(
        "energy",
        "1",
        "Energy",
        "holding:100",
        "uint64",
        DataValue::Unsigned(9_007_199_254_740_993),
        SimulatorPointAccess::ReadOnly,
    ));
    let BackendResult::SimulatorStarted(info) = service
        .request(BackendCommand::StartConfiguredSimulator { profile: fixture })
        .await?
    else {
        return Err("Missing simulator".into());
    };
    for mode in ["pass", "rounded", "stale-only"] {
        let mut input = IndustrialDefinition {
            host: info.endpoint.host.clone(),
            port: info.endpoint.port,
            ..Default::default()
        };
        input.point.target = "holding:100".into();
        input.point.data_type = "uint64".into();
        let gateway = Gateway {
            input,
            bus: broadcast::channel(16).0,
            mode,
            commands: Default::default(),
            end: CancellationToken::new(),
        };
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let address = listener.local_addr()?;
        let stop = CancellationToken::new();
        let closed = stop.clone();
        let app = Router::new()
            .route("/events", get(events))
            .route("/trigger", get(trigger))
            .with_state(gateway.clone());
        let server = AbortOnDropHandle::new(tokio::spawn(async move {
            axum::serve(listener, app)
                .with_graceful_shutdown(closed.cancelled_owned())
                .await
        }));
        let outcome = run(owner, root, &gateway, address).await;
        gateway.end.cancel();
        stop.cancel();
        server.await??;
        drop(TcpListener::bind(address).await?);
        outcome?;
        assert_eq!(
            gateway.commands.load(Ordering::SeqCst),
            if mode == "pass" { 2 } else { 1 }
        );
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
    assert_eq!(
        events
            .iter()
            .filter(|e| e.kind == SimulatorEventKind::Request)
            .count(),
        8
    );
    assert!(events
        .iter()
        .all(|e| e.operation != Some(OperationKind::Write)));
    service
        .request(BackendCommand::StopSimulator {
            simulator_id: info.id,
        })
        .await?;
    drop(TcpListener::bind(info.endpoint.authority()).await?);
    Ok(())
}
async fn run(
    owner: &TursoStorageClient,
    root: &Path,
    gateway: &Gateway,
    address: std::net::SocketAddr,
) -> Result<()> {
    let mut workspace = DesktopWorkspace::create(
        Arc::new(owner.clone()),
        format!("Telemetry {}", gateway.mode),
    )
    .await?;
    let collection = workspace
        .create_collection(None, "Gateway path".into())
        .await?
        .value
        .id;
    let stream = workspace
        .create_definition(RequestDefinition::new(
            "Gateway telemetry",
            ProtocolDefinition::Sse(SseDefinition {
                url: format!("http://{address}/events"),
                event_type: "measurement".into(),
                ..Default::default()
            }),
        ))
        .await?;
    workspace.save_request(stream, Some(collection)).await?;
    let http = workspace
        .create_definition(RequestDefinition::new(
            "Trigger gateway acquisition",
            ProtocolDefinition::Http(HttpDefinition {
                url: format!("http://{address}/trigger"),
                ..Default::default()
            }),
        ))
        .await?;
    workspace.save_request(http, Some(collection)).await?;
    let step = |name: &str, source, action, rules| ScenarioStep {
        id: StepId::new(),
        name: name.into(),
        source,
        action,
        bindings: vec![],
        rules,
    };
    let profile = ScenarioProfile {
        version: 1,
        id: RunProfileId::new(),
        name: format!("Device to telemetry {}", gateway.mode),
        collection,
        environment: None,
        options: RunOptions {
            iterations: if gateway.mode == "pass" { 2 } else { 1 },
            timeout_ms: 2000,
            ..Default::default()
        },
        steps: vec![
            step(
                "Listen before acquisition",
                ScenarioSource::SavedRequest(stream),
                StepAction::SseListen(SseListen {
                    scope: "telemetry".into(),
                    lifetime_ms: 10000,
                }),
                Default::default(),
            ),
            step(
                "Capture device reference",
                ScenarioSource::ModbusRead(gateway.input.clone()),
                StepAction::IndustrialRead,
                StepRules {
                    assertions: vec![],
                    extractors: vec![Extractor {
                        pointer: "/value/0".into(),
                        variable: "device_value".into(),
                    }],
                },
            ),
            step(
                "Trigger independent gateway",
                ScenarioSource::SavedRequest(http),
                StepAction::Request,
                StepRules {
                    assertions: vec![Assertion::Status { code: 200 }],
                    extractors: vec![Extractor {
                        pointer: "/job".into(),
                        variable: "measurement_job".into(),
                    }],
                },
            ),
            step(
                "Verify telemetry value",
                ScenarioSource::SavedRequest(stream),
                StepAction::AwaitEvent(EventMatch {
                    scope: "telemetry".into(),
                    pointer: "/job".into(),
                    variable: "measurement_job".into(),
                }),
                StepRules {
                    assertions: vec![Assertion::EqualsVariable {
                        pointer: "/reading".into(),
                        variable: "device_value".into(),
                        value_type: ScalarType::Number,
                    }],
                    extractors: vec![],
                },
            ),
            step(
                "Close telemetry",
                ScenarioSource::SavedRequest(stream),
                StepAction::CloseListener {
                    scope: "telemetry".into(),
                },
                Default::default(),
            ),
        ],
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
    let id = ExecutionId::new();
    let (progress, _) = tokio::sync::watch::channel(RunProgress {
        id,
        total: captured.total(),
        completed: 0,
        active: None,
    });
    let report = captured
        .run(id, 1, &executor, CancellationToken::new(), progress)
        .await;
    let expected = match gateway.mode {
        "pass" => StepStatus::Passed,
        "rounded" => StepStatus::Failed,
        _ => StepStatus::TimedOut,
    };
    assert_eq!(
        report.report.results[3].status, expected,
        "{:?}",
        report.report
    );
    if gateway.mode == "pass" {
        assert_eq!(report.report.status, RunStatus::Completed)
    }
    assert!(report
        .cleanup
        .iter()
        .all(|v| v.outcome == Cleanup::Acknowledged));
    report.validate()?;
    workspace.scenario_reports().save(&report).await?;
    let text = report.export()?;
    assert!(!text.contains("9007199254740993"));
    tokio::fs::write(root.join(format!("{}.json", gateway.mode)), text).await?;
    Ok(())
}
