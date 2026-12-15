//! Process-level qualification of shared saved and portable scenario execution.
use rustman_application::{
    desktop_workspace::DesktopWorkspace,
    domain::{
        request::{HttpDefinition, ProtocolDefinition, RequestDefinition},
        runner_rules::{Assertion, StepRules},
        scenario::{
            BindingSource, ScenarioProfile, ScenarioSource, ScenarioStep, StepAction, StepBinding,
        },
        ExecutionId, RunProfileId, StepId,
    },
    runner::RunOptions,
};
use rustman_infrastructure::storage::{StorageLimits, TursoStorageClient};
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
#[tokio::main]
async fn main() -> Result<()> {
    tokio::time::timeout(Duration::from_secs(90), qualify()).await?
}
async fn qualify() -> Result<()> {
    let target = PathBuf::from(std::env::var("CARGO_TARGET_DIR")?);
    let root = PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?)
        .join("scenario-portable")
        .join(ExecutionId::new().to_string());
    tokio::fs::create_dir_all(root.join("db")).await?;
    let requests = Arc::new(AtomicUsize::new(0));
    let count = requests.clone();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    let app = axum::Router::new().fallback(axum::routing::get(move |uri: axum::http::Uri| {
        let count = count.clone();
        async move {
            count.fetch_add(1, Ordering::SeqCst);
            if uri.path() == "/slow" {
                tokio::time::sleep(Duration::from_secs(30)).await;
            }
            axum::Json(serde_json::json!({"ok":true,"private":"not-in-report-123"}))
        }
    }));
    let server = tokio::spawn(async move { axum::serve(listener, app).await });
    let owner = TursoStorageClient::connect(
        &target.join("debug/rustman-storaged"),
        &root.join("db/workspace.db"),
        StorageLimits::default(),
    )
    .await?;
    let mut ws = DesktopWorkspace::create(Arc::new(owner.clone()), "Scenario CLI".into()).await?;
    let collection = ws
        .create_collection(None, "Portable".into())
        .await?
        .value
        .id;
    let request = ws
        .create_definition(RequestDefinition::new(
            "Repeated",
            ProtocolDefinition::Http(HttpDefinition {
                url: format!("http://{address}/{{{{path}}}}"),
                ..Default::default()
            }),
        ))
        .await?;
    ws.save_request(request, Some(collection)).await?;
    let profile = ScenarioProfile {
        version: 1,
        id: RunProfileId::new(),
        name: "Portable repeated references".into(),
        collection,
        environment: None,
        options: RunOptions {
            iterations: 2,
            ..Default::default()
        },
        steps: ["first", "second"]
            .iter()
            .map(|path| ScenarioStep {
                id: StepId::new(),
                name: "Repeated name".into(),
                source: ScenarioSource::SavedRequest(request),
                action: StepAction::Request,
                bindings: vec![StepBinding {
                    name: "path".into(),
                    source: BindingSource::Literal((*path).into()),
                }],
                rules: StepRules {
                    assertions: vec![Assertion::Equals {
                        pointer: "/ok".into(),
                        value: true.into(),
                    }],
                    extractors: vec![],
                },
            })
            .collect(),
    };
    ws.save_scenario(profile.clone(), None, None).await?;
    let text = ws.export_scenario_bundle(profile.id, None).await?;
    let first = ws.preview_scenario_import(&text, None).await?;
    let stale = ws.preview_scenario_import(&text, None).await?;
    assert_eq!(first.preview.profiles, 1);
    assert_eq!(first.preview.requests, 1);
    assert_eq!(requests.load(Ordering::SeqCst), 0);
    ws.import_collections(first).await?;
    assert!(ws.import_collections(stale).await.is_err());
    let imported = ws.scenario_repository().list().await?;
    assert_eq!(imported.profiles.len(), 2);
    let copy = imported.profiles.iter().find(|p|p.id != profile.id).unwrap();
    assert_ne!(copy.collection, collection);
    assert_ne!(copy.steps[0].id, profile.steps[0].id);
    assert_ne!(copy.steps[0].saved_request(), Some(request));
    assert_eq!(copy.steps[0].saved_request(), copy.steps[1].saved_request());
    ws.capture_scenario(copy.clone(), None).await?;
    let mut excluded: serde_json::Value = serde_json::from_str(&text)?;
    excluded["excluded_authentication"] = true.into();
    assert!(ws.preview_scenario_import(&excluded.to_string(), None).await.is_err());
    assert_eq!(requests.load(Ordering::SeqCst), 0);
    tokio::fs::write(root.join("scenario.json"), &text).await?;
    let workspace = ws.workspace_id();
    owner.close().await;
    let call = |arguments: Vec<String>| {
        let executable = target.join("debug/rustman-runner");
        async move {
            tokio::process::Command::new(executable)
                .args(arguments)
                .output()
                .await
        }
    };
    let file_args = |command: &str, input: &str| {
        vec![
            command.to_string(),
            "--input".into(),
            root.join(input).display().to_string(),
        ]
    };
    let inspect = call(file_args("inspect-scenario", "scenario.json")).await?;
    assert!(
        inspect.status.success(),
        "{}",
        String::from_utf8_lossy(&inspect.stderr)
    );
    assert_eq!(requests.load(Ordering::SeqCst), 0);
    let mut args = file_args("run-scenario-file", "scenario.json");
    args.extend([
        "--report".into(),
        root.join("report.json").display().to_string(),
        "--junit".into(),
        root.join("report.xml").display().to_string(),
    ]);
    let output = call(args).await?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&output.stdout)?;
    let decoded: rustman_application::runner::scenario::ScenarioReport =
        serde_json::from_value(report["scenario"].clone())?;
    decoded.validate()?;
    assert_eq!(decoded.report.results.len(), 4);
    assert_eq!(requests.load(Ordering::SeqCst), 4);
    assert!(!String::from_utf8_lossy(&output.stdout).contains("not-in-report-123"));
    let xml = tokio::fs::read_to_string(root.join("report.xml")).await?;
    for step in &profile.steps {
        assert!(xml.contains(&step.id.to_string()));
    }
    let saved = vec![
        "--database".into(),
        root.join("db/workspace.db").display().to_string(),
        "--workspace".into(),
        workspace.to_string(),
        "--storage-worker".into(),
        target.join("debug/rustman-storaged").display().to_string(),
    ];
    let mut args = saved.clone();
    args.extend([
        "run-scenario".into(),
        "--profile".into(),
        profile.id.to_string(),
    ]);
    assert!(call(args).await?.status.success());
    assert_eq!(requests.load(Ordering::SeqCst), 8);
    let mut args = saved;
    args.extend([
        "export-scenario".into(),
        "--profile".into(),
        profile.id.to_string(),
    ]);
    assert!(call(args).await?.status.success());
    for mode in [
        "invalid-version",
        "excluded-authentication",
        "missing-input",
        "stale-reference",
        "unapproved-write",
        "business-fail",
        "output-fail",
    ] {
        let mut packet: serde_json::Value = serde_json::from_str(&text)?;
        let mut p = profile.clone();
        match mode {
            "invalid-version" => packet["version"] = 999.into(),
            "excluded-authentication" => {
                packet["data"]["requests"][0]["definition"]["protocol"]["input"]["headers"] = serde_json::json!([{"enabled":true,"key":"Authorization","value":"Bearer not-to-send"}])
            }
            "missing-input" => {
                packet["data"]["requests"][0]["definition"]["protocol"]["input"]["url"] =
                    "{{ENDPOINT}}".into()
            }
            "stale-reference" => packet["references"] = serde_json::json!([]),
            "unapproved-write" => {
                p.options.iterations = 1;
                p.options.stop_on_failure = true;
                p.steps.truncate(1);
                p.steps[0].source = ScenarioSource::ModbusRead(Default::default());
                p.steps[0].action = StepAction::ModbusWriteReadback {
                    value: "[42]".into(),
                };
                p.steps[0].bindings.clear();
                p.steps[0].rules = Default::default();
                packet["profile"] = serde_json::to_value(&p)?;
                packet["references"] = serde_json::json!([]);
                packet["data"]["requests"] = serde_json::json!([]);
            }
            "business-fail" => {
                p.steps[0].rules.assertions = vec![Assertion::Equals {
                    pointer: "/ok".into(),
                    value: false.into(),
                }];
                packet["profile"] = serde_json::to_value(&p)?;
            }
            _ => {}
        }
        let name = format!("{mode}.json");
        tokio::fs::write(root.join(&name), serde_json::to_vec(&packet)?).await?;
        let before = requests.load(Ordering::SeqCst);
        let mut args = file_args("run-scenario-file", &name);
        if mode == "output-fail" {
            args.extend([
                "--report".into(),
                root.join("missing/report.json").display().to_string(),
            ]);
        }
        let output = call(args).await?;
        assert_eq!(
            output.status.code(),
            Some(match mode {
                "business-fail" => 1,
                "output-fail" => 4,
                _ => 2,
            }),
            "{mode}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        if matches!(
            mode,
            "invalid-version"
                | "excluded-authentication"
                | "missing-input"
                | "stale-reference"
                | "unapproved-write"
        ) {
            assert_eq!(requests.load(Ordering::SeqCst), before);
        }
        tokio::fs::write(root.join(format!("{mode}.stdout")), output.stdout).await?;
    }
    let mut packet: serde_json::Value = serde_json::from_str(&text)?;
    packet["data"]["requests"][0]["definition"]["protocol"]["input"]["url"] =
        format!("http://{address}/slow").into();
    tokio::fs::write(root.join("slow.json"), serde_json::to_vec(&packet)?).await?;
    let before = requests.load(Ordering::SeqCst);
    let child = tokio::process::Command::new(target.join("debug/rustman-runner"))
        .args(file_args("run-scenario-file", "slow.json"))
        .kill_on_drop(true)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()?;
    let pid = child.id().ok_or("missing PID")?;
    tokio::time::timeout(Duration::from_secs(5), async {
        while requests.load(Ordering::SeqCst) == before {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await?;
    assert!(tokio::process::Command::new("/bin/kill")
        .args(["-INT", &pid.to_string()])
        .status()
        .await?
        .success());
    let output = child.wait_with_output().await?;
    assert_eq!(
        output.status.code(),
        Some(3),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    tokio::fs::write(root.join("canceled.json"), output.stdout).await?;
    server.abort();
    let _ = server.await;
    println!("PASS: no-traffic inspection/rejection, saved/portable repeated steps, identity-aware JUnit, safe reports, output failure and SIGINT; {}",root.display());
    Ok(())
}
