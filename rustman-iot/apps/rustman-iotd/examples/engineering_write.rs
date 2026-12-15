//! Real loopback evidence for typed authoring; no automatic retries or physical actuation claim.
use rustman_iot_api::{
    BackendCommand, BackendResult, ConnectionOptions, DataValue, OperationKind, ProtocolId,
    SimulatorEventKind, SimulatorProfile,
};
use rustman_iot_application::{preview_engineering_write, Point};
use rustman_iot_client::ChildBackendClient;
use std::{path::PathBuf, time::Duration};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
#[tokio::main]
async fn main() -> Result<()> {
    tokio::time::timeout(Duration::from_mins(1), qualify()).await?
}
async fn qualify() -> Result<()> {
    let root = PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?).join(format!("engineering-write-{}",std::process::id()));
    std::fs::create_dir(&root)?;
    let mut worker=ChildBackendClient::spawn(std::env::var("RUSTMAN_IOTD_PATH")?)?;
    let result=exercise(&mut worker).await;
    worker.shutdown().await?;
    result?;
    std::fs::write(root.join("result.txt"),"PASS: 36 typed write/readback combinations; integer bounds, fractions, nonfinite/scaled values and read-only areas rejected before any operation\n")?;
    println!("PASS: typed Modbus scalar -> explicit raw preview -> one write/readback; {}",root.display());
    Ok(())
}
async fn exercise(worker:&mut ChildBackendClient)->Result<()> {
    let BackendResult::SimulatorStarted(service)=worker.request(BackendCommand::StartConfiguredSimulator{
        profile:SimulatorProfile::new(ProtocolId::ModbusTcp,"127.0.0.1:0")}).await? else {return Err("Missing simulator".into())};
    let BackendResult::Connected{session_id}=worker.request(BackendCommand::Connect{protocol:ProtocolId::ModbusTcp,
        options:ConnectionOptions::new(service.endpoint.clone(),Duration::from_secs(2))}).await? else {return Err("Missing connection".into())};
    let cases=[("bool","true",DataValue::Boolean(true)),("uint16","65535",DataValue::Unsigned(65535)),
        ("int16","-32768",DataValue::Signed(-32768)),("uint32","4294967295",DataValue::Unsigned(u64::from(u32::MAX))),
        ("int32","-2147483648",DataValue::Signed(i64::from(i32::MIN))),("uint64","18446744073709551615",DataValue::Unsigned(u64::MAX)),
        ("int64","-9223372036854775808",DataValue::Signed(i64::MIN)),("float32","1.5",DataValue::Float(1.5)),("float64","-2.25",DataValue::Float(-2.25))];
    for (kind,text,expected) in cases {
        for (order,swap) in [("big",false),("big",true),("little",false),("little",true)] {
            let point=Point{data_type:kind.into(),word_order:order.into(),byte_swap:swap,target:if kind=="bool" {"coil:0"}else{"holding:0"}.into(),..Default::default()};
            let preview=preview_engineering_write(&point,&ProtocolId::ModbusTcp,text,true)?;
            let raw=preview.write.value.clone().unwrap();
            assert_eq!(point.decode(&ProtocolId::ModbusTcp,&raw)?,DataValue::List(vec![expected.clone()]));
            assert!(matches!(worker.request(BackendCommand::Execute{session_id:session_id.clone(),request:preview.write}).await?,BackendResult::Operation(_)));
            let BackendResult::Operation(read)=worker.request(BackendCommand::Execute{session_id:session_id.clone(),request:preview.read_back.unwrap()}).await? else {return Err("Missing readback".into())};
            assert_eq!(read.value,raw);
            assert_eq!(point.decode(&ProtocolId::ModbusTcp,&read.value)?,DataValue::List(vec![expected.clone()]));
        }
    }
    for (kind,value) in [("uint16","65536"),("int16","-32769"),("uint64","18446744073709551616"),("uint32","1.1"),("float32","NaN"),("float32","1e99"),("float64","inf")] {
        assert!(preview_engineering_write(&Point{data_type:kind.into(),..Default::default()},&ProtocolId::ModbusTcp,value,true).is_err());
    }
    for point in [Point{scale:"0.1".into(),..Default::default()},Point{offset:"1".into(),..Default::default()},Point{target:"input:0".into(),..Default::default()},Point{count:2,..Default::default()}] {
        assert!(preview_engineering_write(&point,&ProtocolId::ModbusTcp,"12",true).is_err());
    }
    let BackendResult::SimulatorEvents(events)=worker.request(BackendCommand::ListSimulatorEvents{simulator_id:service.id.clone(),after_sequence:0,limit:500}).await? else {return Err("Missing service events".into())};
    assert_eq!(events.iter().filter(|e|e.kind==SimulatorEventKind::Request&&e.operation==Some(OperationKind::Write)).count(),36);
    worker.request(BackendCommand::Disconnect{session_id}).await?;
    worker.request(BackendCommand::StopSimulator{simulator_id:service.id}).await?;
    drop(tokio::net::TcpListener::bind(service.endpoint.authority()).await?);
    Ok(())
}
