//! Worker-backed RTU reads over socat PTYs; not physical RS-485 qualification.
#[path="support/portable_example.rs"]
mod portable_example;
use rustman_application::{desktop_workspace::DesktopWorkspace, domain::{
    request::{IndustrialDefinition, industrial::ModbusTransport},
    runner_rules::{Assertion, StepRules}, scenario::{ScenarioProfile, ScenarioSource, ScenarioStep, StepAction},
    ExecutionId, RunProfileId, StepId,
}, runner::{RunOptions, RunProgress, RunStatus}};
use rustman_infrastructure::storage::{StorageLimits, TursoStorageClient};
use rustman_iot_api::*;
use rustman_iot_client::ChildBackendClient;
use rustman_serial::test_support::SocatPair;
use std::{path::{Path, PathBuf}, sync::Arc, time::Duration};
use tokio_util::sync::CancellationToken;
type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
#[tokio::main]
async fn main() -> Result<()> { tokio::time::timeout(Duration::from_secs(90), qualify()).await? }
async fn qualify() -> Result<()> {
    let root=PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?).join("scenario-rtu").join(ExecutionId::new().to_string());
    tokio::fs::create_dir_all(&root).await?;
    let target=PathBuf::from(std::env::var("CARGO_TARGET_DIR")?);
    let owner=TursoStorageClient::connect(&target.join("debug/rustman-storaged"),&root.join("workspace.db"),StorageLimits::default()).await?;
    let result=exercise(&owner,&root).await; owner.close().await; result?;
    println!("PASS: RTU worker reads, framing/write rejection, deadline/Stop/busy admission, no write events and serial reopen; {}",root.display());
    Ok(())
}
async fn exercise(owner:&TursoStorageClient,root:&Path)->Result<()> {
    for mode in ["read","deadline","cancel","busy","invalid","write-rejected"] {
        let pair=SocatPair::spawn();
        let mut worker=ChildBackendClient::spawn(std::env::var("RUSTMAN_IOTD_PATH")?)?;
        let result=fixture(&mut worker,owner,root,&pair,mode).await;
        worker.shutdown().await?;
        drop(rustman_serial::open(&pair.config(false))?);
        drop(rustman_serial::open(&pair.config(true))?);
        result?;
    }
    Ok(())
}
async fn fixture(worker:&mut ChildBackendClient,owner:&TursoStorageClient,root:&Path,pair:&SocatPair,mode:&str)->Result<()> {
    let mut service=SimulatorProfile::new(ProtocolId::ModbusRtu,pair.b.to_str().unwrap());
    service.options.extend([("virtual_port".into(),DataValue::Text("true".into())),("parity".into(),DataValue::Text("None".into()))]);
    if matches!(mode,"deadline"|"cancel") {service.options.insert("response_delay_ms".into(),DataValue::Unsigned(1500));}
    let mut device=SimulatorDevice::new("1","Unit 1");device.options.insert("unit_id".into(),DataValue::Unsigned(1));service.devices.push(device);
    service.points.push(SimulatorDataPoint::new("counter","1","Counter","holding:0","uint16",DataValue::Unsigned(42),SimulatorPointAccess::ReadOnly));
    if mode=="read" {
        let mut reference=service.clone(); reference.bind="REPLACE_WITH_SERVICE_PTY".into();
        tokio::fs::create_dir_all(root.join("examples")).await?;
        tokio::fs::write(root.join("examples/modbus-rtu.service.json"),serde_json::to_string_pretty(&reference)?).await?;
    }
    let BackendResult::SimulatorStarted(info)=worker.request(BackendCommand::StartConfiguredSimulator{profile:service}).await? else {return Err("Missing RTU service".into())};
    let workspace=DesktopWorkspace::create(Arc::new(owner.clone()),format!("RTU {mode}")).await?;
    let collection=workspace.create_collection(None,"RTU observations".into()).await?.value.id;
    let mut input=IndustrialDefinition {transport:ModbusTransport::Rtu,serial:pair.config(false),..Default::default()};
    if mode=="invalid" {input.serial.parity=rustman_serial::Parity::Even;}
    let profile=ScenarioProfile {version:1,id:RunProfileId::new(),name:mode.into(),collection,environment:None,
        options:RunOptions {timeout_ms:if mode=="deadline" {400} else {5000},..Default::default()},steps:vec![ScenarioStep{
            id:StepId::new(),name:"Read RTU counter".into(),source:ScenarioSource::ModbusRead(input),
            action:if mode=="write-rejected" {StepAction::ModbusWriteReadback{value:"[43]".into()}}else{StepAction::IndustrialRead},
            bindings:vec![],rules:StepRules {assertions:vec![Assertion::Equals{pointer:"/value/0".into(),value:42.into()}],extractors:vec![]},
        }]};
    let mut runtime_inputs=Default::default();
    let mut captured=if matches!(mode,"invalid"|"write-rejected") {
        assert!(workspace.capture_scenario(profile,None).await.is_err());None
    } else if mode=="read" {
        let (captured,inputs)=portable_example::capture(owner,&workspace,profile,root,"modbus-rtu-read").await?;
        runtime_inputs=inputs;Some(captured)
    } else {Some(workspace.capture_scenario(profile,None).await?)};
    let held=if mode=="busy" {Some(rustman_serial::open(&pair.config(false))?)}else{None};
    if let Some(captured)=captured.as_mut() {
        let prep=rustman_application::preparation::PreparationOptions::default();
        captured.review(&prep)?;captured.plan_mut().bind_inputs(runtime_inputs,&prep.authentication,false)?;
    }
    if let Some(captured)=captured {
        let executor=rustman_runner_host::executor(rustman_runner_host::grpc_service(),Arc::new(rustman_infrastructure::script::ScriptWorkerClient::installed()),Default::default());
        let token=CancellationToken::new();let cancel=token.clone();let stop=mode=="cancel";
        let task=tokio::spawn(async move {if stop {tokio::time::sleep(Duration::from_millis(250)).await;cancel.cancel();}});
        let id=ExecutionId::new();let(progress,_)=tokio::sync::watch::channel(RunProgress{id,total:captured.total(),completed:0,active:None});
        let report=captured.run(id,1,&executor,token,progress).await;task.await?;
        assert_eq!(report.report.status,match mode {"read"=>RunStatus::Completed,"cancel"=>RunStatus::Canceled,_=>RunStatus::Failed},"{mode}: {:?}",report.report);
        tokio::fs::write(root.join(format!("{mode}.json")),report.export()?).await?;
    }
    drop(held);
    let BackendResult::SimulatorEvents(events)=worker.request(BackendCommand::ListSimulatorEvents{simulator_id:info.id.clone(),after_sequence:0,limit:100}).await? else {return Err("Missing RTU events".into())};
    assert!(events.iter().all(|e|e.operation!=Some(OperationKind::Write)));
    let count=events.iter().filter(|e|e.kind==SimulatorEventKind::Request).count();
    assert_eq!(count,usize::from(matches!(mode,"read"|"deadline"|"cancel")),"{mode}");
    worker.request(BackendCommand::StopSimulator{simulator_id:info.id}).await?;
    Ok(())
}
