//! Real-worker/HTTP qualification of typed rules and iteration-local correlation.
use rustman_application::{
    desktop_workspace::DesktopWorkspace,
    domain::{
        request::{HttpDefinition, ProtocolDefinition, RequestDefinition},
        runner_rules::{
            Assertion, Extractor, NumericCheck, NumericComparison, ScalarType, StepRules,
            TextComparison,
        },
        scenario::{
            BindingSource, ScenarioProfile, ScenarioStep, StepAction, StepBinding,
            CORRELATION_VARIABLE,
        },
        ExecutionId, RunProfileId, StepId,
    },
    runner::{rules::RuleOutcome, RunOptions, RunProgress, RunStatus, StepStatus},
};
use rustman_infrastructure::storage::{StorageLimits, TursoStorageClient};
use rustman_network::test_support::{LocalHttpResponse, LocalHttpServer};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio_util::sync::CancellationToken;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tokio::time::timeout(Duration::from_secs(60), qualify()).await??;
    Ok(())
}
async fn qualify() -> Result<(), Box<dyn std::error::Error>> {
    let target = PathBuf::from(std::env::var("CARGO_TARGET_DIR")?);
    let root = PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?)
        .join("scenario-business-rules")
        .join(ExecutionId::new().to_string());
    tokio::fs::create_dir_all(&root).await?;
    let owner = TursoStorageClient::connect(
        &target.join("debug/rustman-storaged"),
        &root.join("workspace.db"),
        StorageLimits::default(),
    )
    .await?;
    let outcome = exercise(&owner, &root).await;
    owner.close().await;
    outcome?;
    println!("PASS: typed business rules, exact integer boundaries, runtime expectations, iteration isolation and metadata-only reports; {}", root.display());
    Ok(())
}
async fn exercise(
    owner: &TursoStorageClient,
    root: &Path,
) -> Result<(), Box<dyn std::error::Error>> {
    let ids = Arc::new(Mutex::new(Vec::new()));
    let seen = ids.clone();
    let server = LocalHttpServer::spawn(4, move |index, request| {
        let line = std::str::from_utf8(request).unwrap().lines().next().unwrap();
        let path = line.split_whitespace().nth(1).unwrap();
        let parts: Vec<_> = path.trim_start_matches('/').split('/').collect();
        assert_eq!(parts[0], if index % 2 == 0 { "first" } else { "second" });
        assert_eq!(parts[1].len(), 36);
        seen.lock().unwrap().push(parts[1].to_string());
        LocalHttpResponse::json(serde_json::json!({"id":parts[1], "integer":u64::MAX, "temperature":10.05, "negative":-3, "state":"device ready", "enabled":true}).to_string())
    }).await;
    let mut workspace = DesktopWorkspace::create(
        Arc::new(owner.clone()),
        "Business rule qualification".into(),
    )
    .await?;
    let collection = workspace
        .create_collection(None, "Finite checks".into())
        .await?
        .value
        .id;
    let request = workspace
        .create_definition(RequestDefinition::new(
            "Saved request",
            ProtocolDefinition::Http(HttpDefinition {
                url: server.url("/{{path}}/{{RUN_CORRELATION_ID}}"),
                ..Default::default()
            }),
        ))
        .await?;
    workspace.save_request(request, Some(collection)).await?;
    let assertions = vec![
        Assertion::Number {
            pointer: "/integer".into(),
            check: NumericCheck::Compare {
                comparison: NumericComparison::Equals,
                value: u64::MAX.into(),
            },
        },
        Assertion::Number {
            pointer: "/negative".into(),
            check: NumericCheck::Range {
                min: (-5).into(),
                max: 0.into(),
            },
        },
        Assertion::Number {
            pointer: "/temperature".into(),
            check: NumericCheck::Approx {
                value: 10.into(),
                absolute: serde_json::Number::from_f64(0.1).unwrap(),
                relative: 0.into(),
            },
        },
        Assertion::Text {
            pointer: Some("/state".into()),
            comparison: TextComparison::EndsWith,
            value: "ready".into(),
        },
        Assertion::EqualsVariable {
            pointer: "/id".into(),
            variable: CORRELATION_VARIABLE.into(),
            value_type: ScalarType::String,
        },
    ];
    let mut profile = ScenarioProfile {
        version: 1,
        id: RunProfileId::new(),
        name: "Business checks".into(),
        collection,
        environment: None,
        options: RunOptions {
            iterations: 2,
            ..Default::default()
        },
        steps: vec![],
    };
    for path in ["first", "second"] {
        profile.steps.push(ScenarioStep {
            id: StepId::new(),
            name: format!("Step {path}"),
            source: rustman_application::domain::scenario::ScenarioSource::SavedRequest(request),
            action: StepAction::Request,
            bindings: vec![StepBinding {
                name: "path".into(),
                source: BindingSource::Literal(path.into()),
            }],
            rules: StepRules {
                assertions: if path == "first" {
                    assertions.clone()
                } else {
                    vec![Assertion::EqualsVariable {
                        pointer: "/id".into(),
                        variable: "prior_id".into(),
                        value_type: ScalarType::String,
                    }]
                },
                extractors: if path == "first" {
                    vec![Extractor {
                        pointer: "/id".into(),
                        variable: "prior_id".into(),
                    }]
                } else {
                    vec![]
                },
            },
        });
    }
    let report = run(&workspace, profile.clone()).await?;
    assert_eq!(report.report.status, RunStatus::Completed);
    assert!(report
        .report
        .results
        .iter()
        .all(|r| r.status == StepStatus::Passed));
    let serialized = report.export()?;
    tokio::fs::write(root.join("passed.json"), &serialized).await?;
    server.finish().await;
    {
        let ids = ids.lock().unwrap();
        assert_eq!(ids[0], ids[1]);
        assert_eq!(ids[2], ids[3]);
        assert_ne!(ids[0], ids[2]);
        assert!(ids.iter().all(|id| !serialized.contains(id)));
    }

    let failures = [
        (
            Assertion::Number {
                pointer: "/integer".into(),
                check: NumericCheck::Compare {
                    comparison: NumericComparison::Equals,
                    value: (u64::MAX - 1).into(),
                },
            },
            RuleOutcome::Mismatch,
        ),
        (
            Assertion::Number {
                pointer: "/integer".into(),
                check: NumericCheck::Compare {
                    comparison: NumericComparison::Equals,
                    value: serde_json::Number::from_f64(u64::MAX as f64).unwrap(),
                },
            },
            RuleOutcome::PrecisionLoss,
        ),
        (
            Assertion::Number {
                pointer: "/state".into(),
                check: NumericCheck::Range {
                    min: 0.into(),
                    max: 1.into(),
                },
            },
            RuleOutcome::TypeMismatch,
        ),
        (
            Assertion::Text {
                pointer: Some("/state".into()),
                comparison: TextComparison::Equals,
                value: "wrong".into(),
            },
            RuleOutcome::Mismatch,
        ),
        (
            Assertion::Exists {
                pointer: "/absent".into(),
            },
            RuleOutcome::Missing,
        ),
    ];
    let server = LocalHttpServer::spawn(failures.len(), |_, _| {
        LocalHttpResponse::json(
            serde_json::json!({"integer":u64::MAX, "state":"ready"}).to_string(),
        )
    })
    .await;
    let opened = workspace.opened_request(request).unwrap();
    let mut definition = opened.definition;
    if let ProtocolDefinition::Http(http) = &mut definition.protocol {
        http.url = server.url("/");
    }
    workspace
        .edit_request(request, opened.edit_revision, definition)
        .await?;
    workspace.save_request(request, Some(collection)).await?;
    profile.steps.truncate(1);
    profile.options.iterations = 1;
    profile.steps[0].rules.extractors.clear();
    for (index, (assertion, outcome)) in failures.into_iter().enumerate() {
        profile.steps[0].rules.assertions = vec![assertion];
        let report = run(&workspace, profile.clone()).await?;
        assert_eq!(report.report.status, RunStatus::Failed);
        assert_eq!(report.report.results[0].rules[0].outcome, outcome);
        tokio::fs::write(root.join(format!("failed-{index}.json")), report.export()?).await?;
    }
    server.finish().await;

    // A missing prior-iteration extraction must fail before opening any socket.
    profile.steps[0].rules.assertions = vec![Assertion::EqualsVariable {
        pointer: "/id".into(),
        variable: "prior_id".into(),
        value_type: ScalarType::String,
    }];
    let mut captured = workspace.capture_scenario(profile.clone(), None).await?;
    let preparation = rustman_application::preparation::PreparationOptions::default();
    assert!(captured
        .plan_mut()
        .bind_inputs(Default::default(), &preparation.authentication, false)
        .is_err());
    profile.steps[0].bindings.push(StepBinding {
        name: CORRELATION_VARIABLE.into(),
        source: BindingSource::Literal("override".into()),
    });
    assert!(workspace.capture_scenario(profile, None).await.is_err());
    binary_checks(&mut workspace, collection, root).await?;
    Ok(())
}
async fn run(
    workspace: &DesktopWorkspace,
    profile: ScenarioProfile,
) -> Result<rustman_application::runner::scenario::ScenarioReport, Box<dyn std::error::Error>> {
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
        completed: 0,
        total: captured.total(),
        active: None,
    });
    Ok(captured
        .run(id, 1, &executor, CancellationToken::new(), progress)
        .await)
}

async fn binary_checks(
    workspace: &mut DesktopWorkspace,
    collection: rustman_application::domain::CollectionId,
    root: &Path,
) -> Result<(), Box<dyn std::error::Error>> {
    use futures_util::{SinkExt, StreamExt};
    use rustman_application::domain::request::{WebSocketDefinition, WebSocketPayload};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    let peer = tokio::spawn(async move {
        for _ in 0..4 {
            let (stream, _) = listener.accept().await.unwrap();
            let mut socket = tokio_tungstenite::accept_async(stream).await.unwrap();
            let frame = socket.next().await.unwrap().unwrap();
            assert!(matches!(&frame, tokio_tungstenite::tungstenite::Message::Binary(data) if data.as_ref() == [0, 255, 128]));
            socket.send(frame).await.unwrap();
            let _ = socket.next().await;
        }
    });
    let request = workspace.create_definition(RequestDefinition::new("Binary echo", ProtocolDefinition::Websocket(WebSocketDefinition {
        url:format!("ws://{address}"), payload:WebSocketPayload::Binary { bytes:vec![0, 255, 128] }, ..Default::default()
    }))).await?;
    workspace.save_request(request, Some(collection)).await?;
    for (index, (assertion, outcome)) in [
        (Assertion::Bytes { value:vec![0, 255, 128], offset:None }, RuleOutcome::Passed),
        (Assertion::Bytes { value:vec![255, 128], offset:Some(1) }, RuleOutcome::Passed),
        (Assertion::Bytes { value:vec![], offset:None }, RuleOutcome::Mismatch),
        (Assertion::Text { pointer:None, comparison:TextComparison::Equals, value:String::new() }, RuleOutcome::TypeMismatch),
    ].into_iter().enumerate() {
        let profile = ScenarioProfile { version:1, id:RunProfileId::new(), name:"Original message bytes".into(), collection, environment:None, options:RunOptions::default(),
            steps:vec![ScenarioStep { id:StepId::new(), name:"Binary assertion".into(), source:rustman_application::domain::scenario::ScenarioSource::SavedRequest(request), action:StepAction::WebsocketEcho, bindings:vec![], rules:StepRules { assertions:vec![assertion], extractors:vec![] } }] };
        let report = run(workspace, profile).await?;
        assert_eq!(report.report.results[0].rules[0].outcome, outcome);
        tokio::fs::write(root.join(format!("binary-{index}.json")), report.export()?).await?;
    }
    peer.await?;
    Ok(())
}
