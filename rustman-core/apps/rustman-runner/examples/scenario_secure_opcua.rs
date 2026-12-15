//! Actual secure OPC UA scenarios, with negative trust/identity cases and bounded owner cleanup.
#[path="support/portable_example.rs"]
mod portable_example;
use rustman_application::{desktop_workspace::DesktopWorkspace, domain::{
    request::{OpcUaDefinition, industrial::{OpcUaSecurity, OpcUaSecurityMode}},
    runner_rules::{Assertion, StepRules}, scenario::{ScenarioProfile, ScenarioSource, ScenarioStep, StepAction},
    ExecutionId, RunProfileId, StepId,
}, runner::{RunOptions, RunProgress, RunStatus}};
use rustman_infrastructure::storage::{StorageLimits, TursoStorageClient};
use std::{path::{Path, PathBuf}, sync::Arc, time::Duration};
use tokio_util::sync::CancellationToken;
type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
#[tokio::main]
async fn main() -> Result<()> {
    tokio::time::timeout(Duration::from_secs(150), qualify()).await?
}
async fn qualify() -> Result<()> {
    let root = PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?).join("scenario-secure-opcua").join(ExecutionId::new().to_string());
    tokio::fs::create_dir_all(&root).await?;
    let target = PathBuf::from(std::env::var("CARGO_TARGET_DIR")?);
    let mut peer = tokio::process::Command::new(target.join("debug/examples/secure_scenario_fixture"))
        .arg(root.join("peer")).kill_on_drop(true).spawn()?;
    tokio::time::timeout(Duration::from_secs(30), async {
        while !root.join("peer/ready").exists() { tokio::time::sleep(Duration::from_millis(50)).await; }
    }).await?;
    let port = tokio::fs::read_to_string(root.join("peer/ready")).await?.parse()?;
    let owner = TursoStorageClient::connect(&target.join("debug/rustman-storaged"), &root.join("workspace.db"), StorageLimits::default()).await?;
    let result = exercise(&owner, &root, port).await;
    owner.close().await;
    tokio::fs::write(root.join("peer/finish"), b"finish").await?;
    assert!(tokio::time::timeout(Duration::from_secs(10), peer.wait()).await??.success());
    drop(tokio::net::TcpListener::bind(("127.0.0.1",port)).await?);
    result?;
    println!("PASS: secure OPC UA read/notifications, explicit trust, untrusted/missing identity/no-downgrade rejection, Stop, portable path exclusion; {}", root.display());
    Ok(())
}
async fn exercise(owner: &TursoStorageClient, root: &Path, port: u16) -> Result<()> {
    for mode in ["read", "notifications", "untrusted", "missing", "mismatch", "none", "cancel"] {
        let workspace = DesktopWorkspace::create(Arc::new(owner.clone()), format!("Secure OPC UA {mode}")).await?;
        let collection = workspace.create_collection(None,"Secure observations".into()).await?.value.id;
        let identity = if mode == "untrusted" {"untrusted"} else {"trusted"};
        let mut security = OpcUaSecurity {
            mode: OpcUaSecurityMode::Basic256Sha256SignAndEncrypt,
            pki_dir: root.join(format!("peer/{identity}")).to_str().unwrap().into(),
            certificate_path: tokio::fs::read_to_string(root.join(format!("peer/{identity}-certificate"))).await?,
            private_key_path: tokio::fs::read_to_string(root.join(format!("peer/{identity}-key"))).await?,
        };
        if mode == "missing" { security.private_key_path = root.join("absent.key").to_str().unwrap().into(); }
        if mode == "mismatch" { security.private_key_path = tokio::fs::read_to_string(root.join("peer/untrusted-key")).await?; }
        if mode == "none" { security = Default::default(); }
        let profile = ScenarioProfile { version: 1, id: RunProfileId::new(), name: mode.into(), collection, environment: None,
            options: RunOptions {timeout_ms:15000, ..Default::default()}, steps: vec![ScenarioStep {
                id: StepId::new(), name: "Observe server clock".into(),
                source: ScenarioSource::OpcUa(OpcUaDefinition {security, port, nodes:vec!["i=2258".into()],timeout_ms:12000, ..Default::default()}),
                action: if mode == "notifications" {StepAction::OpcUaNotifications {observations:2}} else if mode=="cancel" {StepAction::OpcUaNotifications {observations:100}} else {StepAction::IndustrialRead},
                bindings:vec![],rules:StepRules {assertions:vec![Assertion::Equals{pointer:"/values/0/good".into(),value:true.into()}],extractors:vec![]},
            }] };
        workspace.save_scenario(profile.clone(),None,None).await?;
        if mode=="read" {
            let portable=workspace.export_scenario_bundle(profile.id,None).await?;
            assert!(!portable.contains(root.to_str().unwrap()));
            assert!(portable.contains("OPCUA_1_PRIVATE_KEY"));
            workspace.preview_scenario_import(&portable,None).await?;
            tokio::fs::write(root.join("portable.json"),portable).await?;
        }
        let (mut captured,runtime_inputs)=if matches!(mode,"read"|"notifications") {
            portable_example::capture(owner,&workspace,profile,root,&format!("opcua-secure-{mode}")).await?
        } else {(workspace.capture_scenario(profile,None).await?,Default::default())};
        let prep=rustman_application::preparation::PreparationOptions::default();
        captured.review(&prep)?;
        captured.plan_mut().bind_inputs(runtime_inputs,&prep.authentication,false)?;
        let executor=rustman_runner_host::executor(rustman_runner_host::grpc_service(),Arc::new(rustman_infrastructure::script::ScriptWorkerClient::installed()),prep);
        let token=CancellationToken::new(); let stop=token.clone();
        let cancel=mode=="cancel";
        let task=tokio::spawn(async move {if cancel {tokio::time::sleep(Duration::from_millis(1500)).await;stop.cancel();}});
        let id=ExecutionId::new(); let (progress,_)=tokio::sync::watch::channel(RunProgress{id,total:captured.total(),completed:0,active:None});
        let report=captured.run(id,1,&executor,token,progress).await;
        task.await?;
        assert_eq!(report.report.status,match mode {"read"|"notifications"=>RunStatus::Completed,"cancel"=>RunStatus::Canceled,_=>RunStatus::Failed},"{mode}: {:?}",report.report);
        let output=report.export()?; assert!(!output.contains(root.to_str().unwrap()));
        tokio::fs::write(root.join(format!("{mode}.json")),output).await?;
    }
    Ok(())
}
