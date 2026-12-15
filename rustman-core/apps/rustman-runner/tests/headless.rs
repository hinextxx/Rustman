//! Real worker, script, HTTP, GraphQL and gRPC parity with the desktop composition.
use rustman_application::{
    desktop_workspace::DesktopWorkspace,
    domain::{
        authentication::ApiKeyAuth,
        request::{
            Authorization, GraphqlDefinition, GrpcDefinition, HttpDefinition, ProtocolDefinition,
            RequestDefinition,
        },
        runner_rules::{Assertion, Extractor, RequestRules, StepRules},
        ExecutionId, RunProfileId, WorkspaceId,
    },
    runner::{RunOptions, RunProfile, RunProgress, RunReport, RunStatus},
    simulator::*,
};
use rustman_infrastructure::storage::{StorageLimits, TursoStorageClient};
use rustman_network::test_support::{LocalHttpResponse, LocalHttpServer};
use std::{
    path::{Path, PathBuf},
    process::Stdio,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};
use tokio::io::AsyncWriteExt;
use tokio_util::sync::CancellationToken;
const CLI: &str = env!("CARGO_BIN_EXE_rustman-runner");
mod websocket;
mod performance;
fn command(db: &Path, worker: &Path, workspace: WorkspaceId) -> tokio::process::Command {
    let mut c = tokio::process::Command::new(CLI);
    c.arg("--database")
        .arg(db)
        .arg("--workspace")
        .arg(workspace.to_string())
        .arg("--storage-worker")
        .arg(worker)
        .kill_on_drop(true);
    c
}
async fn invoke(mut c: tokio::process::Command, secret: Option<&[u8]>) -> std::process::Output {
    c.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = c.spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    if let Some(bytes) = secret {
        stdin.write_all(bytes).await.unwrap();
    }
    drop(stdin);
    tokio::time::timeout(Duration::from_secs(20), child.wait_with_output())
        .await
        .unwrap()
        .unwrap()
}
fn report(output: &std::process::Output, code: i32) -> RunReport {
    assert_eq!(
        output.status.code(),
        Some(code),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!String::from_utf8_lossy(&output.stdout).contains("private-seed"));
    assert!(!String::from_utf8_lossy(&output.stderr).contains("private-key"));
    serde_json::from_value(
        serde_json::from_slice::<serde_json::Value>(&output.stdout).unwrap()["report"].clone(),
    )
    .unwrap()
}
#[tokio::test]
#[ignore = "requires RUSTMAN_STORAGED_TEST_BIN; starts isolated real local services"]
async fn headless_runner_matches_shared_gui_execution_rules_authentication_and_reports() {
    let worker =
        PathBuf::from(std::env::var_os("RUSTMAN_STORAGED_TEST_BIN").expect("storage worker"));
    let directory = std::env::temp_dir().join(format!("rustman-headless-{}", ExecutionId::new()));
    std::fs::create_dir_all(directory.join("data")).unwrap();
    let database = directory.join("data/state.db");
    let calls = Arc::new(AtomicUsize::new(0));
    let observed = calls.clone();
    let server = LocalHttpServer::spawn(if cfg!(unix) { 5 } else { 4 }, move |_, request| {
        assert!(String::from_utf8_lossy(request).contains("private-key"));
        observed.fetch_add(1, Ordering::SeqCst);
        LocalHttpResponse::json(r#"{"name":"private-seed"}"#)
    })
    .await;
    let (services, _) = rustman_infrastructure::simulator::assemble_local_simulators(
        std::num::NonZeroUsize::new(64).unwrap(),
    );
    let gql = services
        .start(SimulatorProfile::loopback(SimulatorKind::Graphql))
        .await
        .unwrap();
    let rpc = services
        .start(SimulatorProfile::loopback(SimulatorKind::Grpc))
        .await
        .unwrap();
    let grpc = rustman_runner_host::grpc_service();
    let schema = grpc
        .discover(rustman_application::protocol::grpc::GrpcConnection {
            endpoint: rpc.endpoints[0].uri.clone(),
            metadata: vec![],
            timeout_ms: 3000,
            security: Default::default(),
        })
        .await
        .unwrap();
    let owner = TursoStorageClient::connect(&worker, &database, StorageLimits::default())
        .await
        .unwrap();
    let mut ws = DesktopWorkspace::create(Arc::new(owner.clone()), "Headless".into())
        .await
        .unwrap();
    let workspace = ws.workspace_id();
    let collection = ws
        .create_collection(None, "Chain".into())
        .await
        .unwrap()
        .value
        .id;
    let key = ApiKeyAuth::default();
    let mut http = HttpDefinition {
        url: server.url("/seed"),
        auth: Authorization::ApiKey(key.clone()),
        ..Default::default()
    };
    http.scripts.after =
        Some("pw.test('ok', () => pw.expect(pw.response.status).toBe(200));".into());
    let definitions = vec![
        RequestDefinition::new("HTTP", ProtocolDefinition::Http(http)),
        RequestDefinition::new(
            "GraphQL",
            ProtocolDefinition::Graphql(GraphqlDefinition {
                url: gql.endpoints[0].uri.clone(),
                query: "query Hello($name:String!) { hello(name:$name) }".into(),
                operation_name: "Hello".into(),
                variables: r#"{"name":"{{person}}"}"#.into(),
                ..Default::default()
            }),
        ),
        RequestDefinition::new(
            "gRPC",
            ProtocolDefinition::Grpc(GrpcDefinition {
                endpoint: rpc.endpoints[0].uri.clone(),
                descriptors: schema.descriptors,
                method: "/rustman.inspection.Inspection/Echo".into(),
                message: r#"{"text":"{{greeting}}"}"#.into(),
                ..Default::default()
            }),
        ),
    ];
    let mut ids = vec![];
    for definition in definitions {
        let id = ws.create_definition(definition).await.unwrap();
        ws.save_request(id, Some(collection)).await.unwrap();
        ids.push(id);
    }
    let rules = vec![
        RequestRules {
            request_id: ids[0],
            rules: StepRules {
                assertions: vec![Assertion::Status { code: 200 }],
                extractors: vec![Extractor {
                    pointer: "/name".into(),
                    variable: "person".into(),
                }],
            },
        },
        RequestRules {
            request_id: ids[1],
            rules: StepRules {
                assertions: vec![],
                extractors: vec![Extractor {
                    pointer: "/data/hello".into(),
                    variable: "greeting".into(),
                }],
            },
        },
        RequestRules {
            request_id: ids[2],
            rules: StepRules {
                assertions: vec![Assertion::Equals {
                    pointer: "/text".into(),
                    value: serde_json::json!("Hello, private-seed!"),
                }],
                extractors: vec![],
            },
        },
    ];
    let profile = RunProfile {
        fixtures: vec![],
        id: RunProfileId::new(),
        name: "Chain".into(),
        collection,
        request_ids: ids.clone(),
        environment: None,
        options: RunOptions::default(),
        rules,
    };
    let set = ws
        .save_run_profile(profile.clone(), None, Some(&grpc))
        .await
        .unwrap();
    let mut fail = profile.clone();
    fail.id = RunProfileId::new();
    fail.name = "Failure".into();
    fail.rules[0].rules.extractors[0].pointer = "/missing".into();
    let set = ws
        .save_run_profile(fail.clone(), set.revision, Some(&grpc))
        .await
        .unwrap();
    let mut slow = profile.clone();
    slow.id = RunProfileId::new();
    slow.name = "Cancelable".into();
    slow.options.delay_ms = 10000;
    ws.save_run_profile(slow.clone(), set.revision, Some(&grpc))
        .await
        .unwrap();
    let prep = rustman_application::preparation::PreparationOptions::default();
    prep.authentication
        .set_api_key(key.clone(), "private-key".into())
        .unwrap();
    let executor = rustman_runner_host::executor(
        grpc.clone(),
        Arc::new(
            rustman_infrastructure::script::ScriptWorkerClient::for_host(std::path::Path::new(CLI)),
        ),
        prep,
    );
    let plan = ws.capture_profile(profile.id, Some(&grpc)).await.unwrap();
    let id = ExecutionId::new();
    let (tx, _) = tokio::sync::watch::channel(RunProgress {
        id,
        completed: 0,
        total: 3,
        active: None,
    });
    let desktop = rustman_application::runner::run_collection(
        plan,
        id,
        1,
        &executor,
        CancellationToken::new(),
        tx,
    )
    .await;
    assert_eq!(desktop.status, RunStatus::Completed, "{desktop:?}");
    exercise_portable_bundle(&ws, profile.id, &worker, &directory, &desktop).await;
    owner.close().await;
    drop(ws);
    let secrets = serde_json::to_vec(
        &serde_json::json!({"credentials":[{"id":key.credential,"value":"private-key"}]}),
    )
    .unwrap();
    let mut c = command(&database, &worker, workspace);
    c.arg("profiles");
    let list = invoke(c, None).await;
    assert!(list.status.success());
    assert_eq!(
        serde_json::from_slice::<Vec<serde_json::Value>>(&list.stdout)
            .unwrap()
            .len(),
        3
    );
    let mut c = command(&database, &worker, workspace);
    c.args(["run", "--profile", &profile.id.to_string()]);
    let missing = invoke(c, None).await;
    assert_eq!(missing.status.code(), Some(2));
    assert!(missing.stdout.is_empty());
    assert!(String::from_utf8_lossy(&missing.stderr).contains("step_1_api_key"));
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    let mut c = command(&database, &worker, workspace);
    c.args([
        "run",
        "--profile",
        &profile.id.to_string(),
        "--secrets-stdin",
        "--report",
    ])
    .arg(directory.join("report.json"));
    let actual = report(&invoke(c, Some(&secrets)).await, 0);
    let signature = |r: &RunReport| {
        r.results
            .iter()
            .map(|s| {
                (
                    s.protocol,
                    s.status,
                    s.http_status,
                    s.grpc_status,
                    s.passed_tests,
                    s.failed_tests,
                    s.rules.clone(),
                )
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(signature(&actual), signature(&desktop));
    assert!(directory.join("report.json").is_file());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(directory.join("report.json"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
    }
    let mut c = command(&database, &worker, workspace);
    c.args([
        "run",
        "--profile",
        &profile.id.to_string(),
        "--secrets-stdin",
        "--report",
    ])
    .arg(directory.join("stdout-failed.json"))
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    let mut child = c.spawn().unwrap();
    drop(child.stdout.take());
    child
        .stdin
        .take()
        .unwrap()
        .write_all(&secrets)
        .await
        .unwrap();
    let output = child.wait_with_output().await.unwrap();
    assert_eq!(output.status.code(), Some(4));
    let retained: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(directory.join("stdout-failed.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(retained["report"]["status"], "Completed");
    let mut c = command(&database, &worker, workspace);
    c.args(["run", "--profile", &fail.id.to_string(), "--secrets-stdin"]);
    let failed = report(&invoke(c, Some(&secrets)).await, 1);
    assert_eq!(
        failed.results[1].status,
        rustman_application::runner::StepStatus::Skipped
    );
    #[cfg(unix)]
    {
        let before = calls.load(Ordering::SeqCst);
        let mut c = command(&database, &worker, workspace);
        c.args(["run", "--profile", &slow.id.to_string(), "--secrets-stdin"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = c.spawn().unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(&secrets)
            .await
            .unwrap();
        tokio::time::timeout(Duration::from_secs(10), async {
            while calls.load(Ordering::SeqCst) == before {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();
        assert!(tokio::process::Command::new("kill")
            .args(["-INT", &child.id().unwrap().to_string()])
            .status()
            .await
            .unwrap()
            .success());
        let output = tokio::time::timeout(Duration::from_secs(5), child.wait_with_output())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(report(&output, 3).status, RunStatus::Canceled);
    }
    let mut c = command(&database, &worker, workspace);
    c.args(["run", "--profile", &profile.id.to_string(), "--report"])
        .arg(&database);
    assert_eq!(invoke(c, None).await.status.code(), Some(2));
    let owner = TursoStorageClient::connect(&worker, &database, StorageLimits::default())
        .await
        .unwrap();
    let mut ws = DesktopWorkspace::load(workspace, Arc::new(owner.clone()))
        .await
        .unwrap();
    assert!(ws
        .projection()
        .await
        .unwrap()
        .workspace
        .environments
        .is_empty());
    assert!(ws
        .recent_runs()
        .await
        .unwrap()
        .iter()
        .any(|r| r.id == actual.id));
    // A referenced collection must survive until its profiles are removed.
    assert!(matches!(
        ws.delete_collection_tree(collection).await,
        Err(rustman_application::documents::StorageError::InvalidInput(_))
    ));
    let mut profiles = ws.run_profiles().await.unwrap();
    for id in [profile.id, fail.id, slow.id] {
        profiles = ws.delete_run_profile(id, profiles.revision).await.unwrap();
    }
    ws.delete_collection_tree(collection).await.unwrap();
    owner.close().await;
    drop(ws);
    let mut c = command(&database, &worker, workspace);
    c.args(["run", "--profile", &profile.id.to_string()]);
    assert_eq!(invoke(c, None).await.status.code(), Some(2));
    services.stop(gql.id).await.unwrap();
    services.stop(rpc.id).await.unwrap();
    server.finish().await;
    std::fs::remove_dir_all(directory).unwrap();
}

async fn exercise_portable_bundle(
    ws: &DesktopWorkspace,
    profile: RunProfileId,
    worker: &Path,
    directory: &Path,
    desktop: &RunReport,
) {
    use rustman_application::exchange::CredentialPolicy;
    let exported = ws
        .export_workflow_bundle(&[profile], CredentialPolicy::Include)
        .await
        .unwrap();
    let input = directory.join("workflow.json");
    std::fs::write(&input, &exported).unwrap();
    let run = || {
        let mut c = tokio::process::Command::new(CLI);
        c.arg("--storage-worker")
            .arg(worker)
            .arg("run-bundle")
            .arg("--input")
            .arg(&input);
        c
    };
    let mut inspect = tokio::process::Command::new(CLI);
    inspect.args(["inspect-bundle", "--input"]).arg(&input);
    let output = invoke(inspect, None).await;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        !serde_json::from_slice::<serde_json::Value>(&output.stdout).unwrap()["requirements"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert_eq!(invoke(run(), None).await.status.code(), Some(2));
    let local = LocalHttpServer::spawn(1, |_, _| {
        LocalHttpResponse::json(r#"{"name":"private-seed"}"#)
    })
    .await;
    let mut bundle: serde_json::Value = serde_json::from_str(&exported).unwrap();
    let requests = bundle["data"]["requests"].as_array_mut().unwrap();
    let http = requests
        .iter_mut()
        .find(|r| r["definition"]["protocol"]["type"] == "http")
        .unwrap();
    let mut definition: RequestDefinition =
        serde_json::from_value(http["definition"].clone()).unwrap();
    let ProtocolDefinition::Http(h) = &mut definition.protocol else {
        panic!()
    };
    h.url = local.url("/seed");
    h.auth = Authorization::None;
    http["definition"] = serde_json::to_value(&definition).unwrap();
    std::fs::write(&input, serde_json::to_vec(&bundle).unwrap()).unwrap();
    let output_path = directory.join("bundle-report.json");
    let mut c = run();
    c.arg("--report").arg(&output_path);
    let actual = report(&invoke(c, None).await, 0);
    assert_eq!(actual.results.len(), 3);
    for (a, b) in actual.results.iter().zip(&desktop.results) {
        assert_eq!(a.protocol, b.protocol);
        assert_eq!(a.status, b.status);
        assert_eq!(a.rules, b.rules);
        assert_eq!(a.passed_tests, b.passed_tests);
        assert_ne!(a.request_id, b.request_id);
    }
    assert!(output_path.is_file());
    assert!(!ws
        .recent_runs()
        .await
        .unwrap()
        .iter()
        .any(|r| r.id == actual.id));
    let mut c = run();
    c.args(["--profile", "0"]);
    assert_eq!(invoke(c, None).await.status.code(), Some(2));
    let mut c = run();
    c.arg("--report").arg(&input);
    assert_eq!(invoke(c, None).await.status.code(), Some(2));
    // The runtime artifact boundary rejects local files even if introduced after static inspection.
    let ProtocolDefinition::Http(h) = &mut definition.protocol else {
        panic!()
    };
    h.scripts.before = Some("request.body = { type: 'file', path: '/etc/hosts' };".into());
    let http = bundle["data"]["requests"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|r| r["definition"]["protocol"]["type"] == "http")
        .unwrap();
    http["definition"] = serde_json::to_value(&definition).unwrap();
    std::fs::write(&input, serde_json::to_vec(&bundle).unwrap()).unwrap();
    let rejected = report(&invoke(run(), None).await, 1);
    assert_eq!(
        rejected.results[0].status,
        rustman_application::runner::StepStatus::Failed
    );
    assert_eq!(rejected.results[0].detail, "HTTP preparation failed");
    assert_eq!(ws.run_profiles().await.unwrap().profiles.len(), 3);
    local.finish().await;
}

#[tokio::test]
#[ignore = "requires RUSTMAN_STORAGED_TEST_BIN; validates managed loopback workflows"]
async fn portable_runtime_inputs_and_owned_fixtures_match_desktop_execution() {
    managed_fixture_parity(false).await;
}

#[tokio::test]
#[ignore = "requires RUSTMAN_STORAGED_TEST_BIN; validates real dataset GUI/CLI parity"]
async fn portable_dataset_rows_match_desktop_execution() {
    managed_fixture_parity(true).await;
}

async fn managed_fixture_parity(dataset: bool) {
    use rustman_application::{
        domain::request::InputRow,
        exchange::ConflictPolicy,
        protocol::grpc::ProtoSource,
        runner::{fixtures::run_with_fixtures, inputs::RuntimeInputs},
    };
    let worker = PathBuf::from(std::env::var_os("RUSTMAN_STORAGED_TEST_BIN").unwrap());
    let dir = tempfile::tempdir().unwrap();
    let grpc = rustman_runner_host::grpc_service();
    let schema = grpc
        .import(vec![ProtoSource {
            name: "inspection.proto".into(),
            content: include_str!("../../../crates/rustman-simulator/proto/inspection.proto")
                .into(),
        }])
        .await
        .unwrap();
    let definitions = [
        RequestDefinition::new(
            "1 HTTP",
            ProtocolDefinition::Http(HttpDefinition {
                url: "{{HTTP_URL}}/configured".into(),
                auth: Authorization::ApiKey(ApiKeyAuth::default()),
                headers: vec![InputRow {
                    enabled: true,
                    key: "X-Run".into(),
                    value: "{{RUN_LABEL}}".into(),
                }],
                ..Default::default()
            }),
        ),
        RequestDefinition::new(
            "2 GraphQL",
            ProtocolDefinition::Graphql(GraphqlDefinition {
                url: "{{GRAPHQL_URL}}".into(),
                query: "query { hello }".into(),
                ..Default::default()
            }),
        ),
        RequestDefinition::new(
            "3 gRPC",
            ProtocolDefinition::Grpc(GrpcDefinition {
                endpoint: "{{GRPC_URL}}".into(),
                method: "/rustman.inspection.Inspection/Echo".into(),
                message: r#"{"text":"workflow"}"#.into(),
                descriptors: schema.descriptors,
                ..Default::default()
            }),
        ),
    ];
    let mut bundle = serde_json::json!({"format":"rustman-workflow","version":1,"data":{"format":"rustman-collections","version":1,"credentials_included":false,"collections":[{"id":0,"parent":null,"name":"Managed fixtures"}],"requests":definitions.iter().map(|d|serde_json::json!({"collection":0,"definition":d})).collect::<Vec<_>>(),"environments":[]},"profiles":[{"name":"Managed smoke","collection":0,"requests":[0,1,2],"environment":null,"options":{"iterations":1,"delay_ms":150,"timeout_ms":5000,"stop_on_failure":true},"rules":[{"request":0,"rules":{"assertions":[{"kind":"status","code":200}],"extractors":[]}},{"request":1,"rules":{"assertions":[{"kind":"exists","pointer":"/data/hello"}],"extractors":[]}},{"request":2,"rules":{"assertions":[{"kind":"status","code":0}],"extractors":[]}}],"fixtures":[{"kind":"http","variable":"HTTP_URL"},{"kind":"graphql","variable":"GRAPHQL_URL"},{"kind":"grpc","variable":"GRPC_URL"}]}]});
    bundle["version"] = serde_json::json!(2);
    bundle["profiles"][0]["fixtures"][0]["configuration"] = serde_json::json!({"routes":[{"name":"Configured response","method":"GET","path":"/configured","response":{"status":201,"headers":[{"name":"content-type","value":"application/json"}],"body":"{\"configured\":true}"}}]});
    bundle["profiles"][0]["fixtures"][1]["configuration"] =
        serde_json::json!({"default_name":"Portable","initial_counter":42});
    bundle["profiles"][0]["fixtures"][2]["configuration"] =
        serde_json::json!({"response_prefix":"portable-"});
    bundle["profiles"][0]["rules"][0]["rules"]["assertions"] = serde_json::json!([{"kind":"status","code":201},{"kind":"equals","pointer":"/configured","value":true}]);
    bundle["profiles"][0]["rules"][1]["rules"]["assertions"] =
        serde_json::json!([{"kind":"equals","pointer":"/data/hello","value":"Hello, Portable!"}]);
    bundle["profiles"][0]["rules"][2]["rules"]["assertions"] = serde_json::json!([{"kind":"status","code":0},{"kind":"equals","pointer":"/text","value":"portable-workflow"}]);
    let bundle_text = serde_json::to_string_pretty(&bundle).unwrap();
    let path = dir.path().join("workflow.json");
    std::fs::write(&path, &bundle_text).unwrap();
    // Optional evidence output is explicit and never the user's normal workspace.
    if let Some(path) = std::env::var_os(if dataset {
        "RUSTMAN_DATASET_WORKFLOW_EVIDENCE"
    } else {
        "RUSTMAN_WORKFLOW_EVIDENCE"
    }) {
        std::fs::write(path, &bundle_text).unwrap();
    }
    let inspect = rustman_application::workflow_bundle::inspect(&bundle_text).unwrap();
    assert_eq!(inspect.profile_inputs[0].len(), 2);
    assert_eq!(inspect.fixtures[0].len(), 3);
    let stdin: &[u8] = if dataset {
        br#"{"dataset":[{"variables":[{"name":"RUN_LABEL","value":"private-row-a"}]},{"variables":[{"name":"RUN_LABEL","value":"private-row-b"}]}],"api_keys":[{"name":"step_1_api_key","value":"private-key"}]}"#
    } else {
        br#"{"variables":[{"name":"RUN_LABEL","value":"private-runtime-value"}],"api_keys":[{"name":"step_1_api_key","value":"private-key"}]}"#
    };
    let make = || {
        let mut c = tokio::process::Command::new(CLI);
        c.arg("--storage-worker")
            .arg(&worker)
            .arg("run-bundle")
            .arg("--input")
            .arg(&path)
            .kill_on_drop(true);
        c
    };
    assert_eq!(invoke(make(), None).await.status.code(), Some(2));
    for invalid in [
        br#"{"variables":[{"name":"unknown","value":"private-key"}]}"#.as_slice(),
        br#"{"variables":[{"name":"RUN_LABEL","value":"a"},{"name":"RUN_LABEL","value":"b"}]}"#,
    ] {
        let mut c = make();
        c.arg("--inputs-stdin");
        let out = invoke(c, Some(invalid)).await;
        assert_eq!(out.status.code(), Some(2));
        assert!(!String::from_utf8_lossy(&out.stderr).contains("private-key"));
    }
    let mut c = make();
    c.arg("--inputs-stdin");
    let junit = dir.path().join("report.xml");
    c.arg("--junit").arg(&junit);
    let out = invoke(c, Some(stdin)).await;
    let cli = report(&out, 0);
    assert_eq!(cli.dataset_rows, if dataset { 2 } else { 0 });
    assert_eq!(cli.results.len(), if dataset { 6 } else { 3 });
    assert!(!String::from_utf8_lossy(&out.stdout).contains("private-row-"));
    let xml = std::fs::read_to_string(&junit).unwrap();
    assert!(!xml.contains("private-"));
    let expected_json = dir.path().join("expected.json");
    std::fs::write(
        &expected_json,
        rustman_application::runner::reports::export_report(&cli).unwrap(),
    )
    .unwrap();
    verify_junit_with_python(&junit, &expected_json);
    if dataset {
        // Exercise CI status mapping independently from transport execution.
        let mut statuses = cli.clone();
        for (row, status) in statuses.results.iter_mut().zip([
            rustman_application::runner::StepStatus::Passed,
            rustman_application::runner::StepStatus::Failed,
            rustman_application::runner::StepStatus::TimedOut,
            rustman_application::runner::StepStatus::Canceled,
            rustman_application::runner::StepStatus::Skipped,
        ]) {
            row.status = status;
            row.name = "Case <&\"'".into();
        }
        let mixed = dir.path().join("statuses.xml");
        std::fs::write(
            &mixed,
            rustman_application::runner::reports::export_junit(&statuses).unwrap(),
        )
        .unwrap();
        std::fs::write(
            &expected_json,
            rustman_application::runner::reports::export_report(&statuses).unwrap(),
        )
        .unwrap();
        verify_junit_with_python(&mixed, &expected_json);
    }
    assert!(cli
        .results
        .iter()
        .all(|r| r.status == rustman_application::runner::StepStatus::Passed));
    assert!(!String::from_utf8_lossy(&out.stdout).contains("private-runtime-value"));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), bundle_text);
    let owner = TursoStorageClient::connect(
        &worker,
        &dir.path().join("desktop.db"),
        StorageLimits::default(),
    )
    .await
    .unwrap();
    let ws = DesktopWorkspace::create(Arc::new(owner.clone()), "Desktop parity".into())
        .await
        .unwrap();
    let (import, ids) = ws
        .preview_workflow_import(&bundle_text, ConflictPolicy::Reject, Some(&grpc))
        .await
        .unwrap();
    ws.import_collections(import).await.unwrap();
    let before = serde_json::to_string(&ws.run_profiles().await.unwrap().profiles).unwrap();
    let saved_before = ws
        .projection()
        .await
        .unwrap()
        .workspace
        .requests
        .iter()
        .map(|r| serde_json::to_string(&r.saved.definition).unwrap())
        .collect::<Vec<_>>();
    let (services, _) = rustman_infrastructure::simulator::assemble_local_simulators(
        std::num::NonZeroUsize::new(8).unwrap(),
    );
    let unrelated = services
        .start(SimulatorProfile::loopback(SimulatorKind::Http))
        .await
        .unwrap();
    for cancel in [false, true] {
        let mut plan = ws.capture_profile(ids[0], Some(&grpc)).await.unwrap();
        let session = plan
            .bind_inputs(
                RuntimeInputs::parse(stdin).unwrap(),
                &Default::default(),
                true,
            )
            .unwrap();
        let executor = rustman_runner_host::executor(
            grpc.clone(),
            Arc::new(
                rustman_infrastructure::script::ScriptWorkerClient::for_host(std::path::Path::new(
                    CLI,
                )),
            ),
            rustman_application::preparation::PreparationOptions {
                authentication: session.clone(),
                ..Default::default()
            },
        );
        let token = CancellationToken::new();
        let stop = token.clone();
        let observed = services.clone();
        let id = ExecutionId::new();
        let (tx, _) = tokio::sync::watch::channel(RunProgress {
            id,
            completed: 0,
            total: plan.total(),
            active: None,
        });
        let run = run_with_fixtures(
            plan,
            id,
            0,
            &executor,
            &session,
            token,
            tx,
            services.clone(),
        );
        let observe = async {
            let instances = tokio::time::timeout(Duration::from_secs(5), async {
                loop {
                    let list = observed.list().await.unwrap();
                    if list.len() == 4 {
                        break list;
                    }
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            })
            .await
            .unwrap();
            if cancel {
                stop.cancel();
            }
            instances
                .into_iter()
                .filter(|i| i.id != unrelated.id)
                .map(|i| i.bound_address)
                .collect::<Vec<_>>()
        };
        let (result, ports) = tokio::join!(run, observe);
        let result = result.unwrap();
        assert_eq!(
            result.status,
            if cancel {
                RunStatus::Canceled
            } else {
                RunStatus::Completed
            }
        );
        if !cancel {
            assert_eq!(
                result
                    .results
                    .iter()
                    .map(|r| (&r.status, r.protocol, r.dataset_row, r.iteration))
                    .collect::<Vec<_>>(),
                cli.results
                    .iter()
                    .map(|r| (&r.status, r.protocol, r.dataset_row, r.iteration))
                    .collect::<Vec<_>>()
            );
        }
        assert_eq!(services.list().await.unwrap().len(), 1);
        for port in ports {
            tokio::net::TcpListener::bind(port)
                .await
                .unwrap_or_else(|error| {
                    panic!("fixture port {port} remains bound after cancel={cancel}: {error:?}")
                });
        }
    }
    services.stop(unrelated.id).await.unwrap();
    assert_eq!(
        serde_json::to_string(&ws.run_profiles().await.unwrap().profiles).unwrap(),
        before
    );
    assert_eq!(
        ws.projection()
            .await
            .unwrap()
            .workspace
            .requests
            .iter()
            .map(|r| serde_json::to_string(&r.saved.definition).unwrap())
            .collect::<Vec<_>>(),
        saved_before
    );
    owner.close().await;
}

fn verify_junit_with_python(xml: &std::path::Path, json: &std::path::Path) {
    let result = std::process::Command::new("python3").arg("-c").arg(r#"
import json, sys, xml.etree.ElementTree as ET
suite = ET.parse(sys.argv[1]).getroot()
report = json.load(open(sys.argv[2]))['report']
rows = report['results']
assert suite.tag == 'testsuite'
assert int(suite.attrib['tests']) == len(rows)
assert int(suite.attrib['failures']) == sum(r['status'] == 'Failed' for r in rows)
assert int(suite.attrib['errors']) == sum(r['status'] == 'TimedOut' for r in rows)
assert int(suite.attrib['skipped']) == sum(r['status'] in ('Skipped','Canceled') for r in rows)
cases = suite.findall('testcase')
assert len(cases) == len(rows)
tags = {'Passed': None, 'Failed': 'failure', 'TimedOut': 'error', 'Canceled': 'skipped', 'Skipped': 'skipped'}
for case, row in zip(cases, rows):
    assert case.attrib['name'].startswith(row['name'])
    assert (list(case)[0].tag if list(case) else None) == tags[row['status']]
    if row.get('dataset_row'):
        assert f"row {row['dataset_row']}, iteration {row['iteration']}" in case.attrib['name']
"#).arg(xml).arg(json).output().unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
}
