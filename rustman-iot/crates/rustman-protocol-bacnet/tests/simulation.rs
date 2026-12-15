use rustman_iot_api::{bacnet::{BacnetCommand, BacnetReply}, simulation::*, ConnectionOptions,
    DataValue, Endpoint, OperationKind, OperationRequest, SimulatorDataPoint, SimulatorPointAccess};
use rustman_iot_runtime::{ProtocolConnector, ProtocolSession};
use rustman_iot_simulator::simulation::SimulationRuntime;
use rustman_protocol_bacnet::{BacnetIpConnector, BacnetIpSimulator, BacnetIpSimulatorConfig};
use std::{collections::BTreeMap, time::Duration};

async fn session(sim: &BacnetIpSimulator) -> Box<dyn ProtocolSession> {
    let mut endpoint = Endpoint::new("127.0.0.1", sim.address().port());
    endpoint.options.insert("local_interface".into(), "127.0.0.1".into());
    BacnetIpConnector.connect(ConnectionOptions::new(endpoint, Duration::from_secs(2))).await.unwrap()
}
async fn read(client: &mut dyn ProtocolSession, target: &str) -> DataValue {
    client.execute(OperationRequest { operation: OperationKind::Read, target: target.into(),
        quantity: None, value: None, options: BTreeMap::new() }).await.unwrap().value
}
async fn write(client: &mut dyn ProtocolSession, value: DataValue) {
    client.execute(OperationRequest { operation: OperationKind::Write, target: "analog-value:1/present-value".into(),
        quantity: None, value: Some(value), options: BTreeMap::from([("priority".into(), DataValue::Unsigned(8))]) }).await.unwrap();
}
async fn cov(client: &mut dyn ProtocolSession, command: BacnetCommand) -> BacnetReply {
    BacnetReply::decode(&client.execute(command.request().unwrap()).await.unwrap().value).unwrap()
}
async fn control(runtime: &SimulationRuntime, ids: &[&str], action: SimulationAction) {
    let snapshot = runtime.snapshot();
    let result = runtime.control(SimulationControl { instance_id: snapshot.instance_id, revision: snapshot.revision,
        point_ids: ids.iter().map(|id| (*id).into()).collect(), action }).await.unwrap();
    assert!(result.failures.is_empty(), "{:?}", result.failures);
}

#[tokio::test]
async fn bacnet_simulation_generates_typed_values_and_resets_without_persisting_live_state() {
    let mut points = vec![
        SimulatorDataPoint::new("a", "", "Analog", "analog-value:1/present-value", "real", DataValue::Float(21.5), SimulatorPointAccess::ReadWrite),
        SimulatorDataPoint::new("b", "", "Binary", "binary-value:1/present-value", "bool", DataValue::Boolean(false), SimulatorPointAccess::ReadWrite),
        SimulatorDataPoint::new("c", "", "Integer", "integer-value:1/present-value", "int32", DataValue::Signed(-4), SimulatorPointAccess::ReadWrite),
    ];
    for (p, value) in points.iter_mut().zip(["22.25", "true", "-3"]) {
        p.simulation = SimulationRule::Sequence { interval_ms: 100, values: vec![value.into()], repeat: false };
    }
    let sim = BacnetIpSimulator::start(BacnetIpSimulatorConfig { points: points.clone(), ..Default::default() }).await.unwrap();
    let runtime = SimulationRuntime::spawn(points.clone(), sim.simulation_target()).unwrap();
    let mut client = session(&sim).await;
    assert!(!runtime.snapshot().capabilities.native_notifications);
    control(&runtime, &["a", "b", "c"], SimulationAction::Start).await;
    tokio::time::timeout(Duration::from_secs(3), async {
        while runtime.snapshot().points.iter().any(|p| p.phase != SimulationPhase::Completed) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }).await.unwrap();
    for (p, expected) in points.iter().zip([DataValue::Float(22.25), DataValue::Unsigned(1), DataValue::Signed(-3)]) {
        assert_eq!(read(&mut *client, &p.target).await, expected);
    }
    control(&runtime, &["a", "b", "c"], SimulationAction::Reset).await;
    assert_eq!(read(&mut *client, &points[0].target).await, DataValue::Float(21.5));
    assert_eq!(points[0].value, DataValue::Float(21.5));
    client.disconnect().await.unwrap();
    runtime.shutdown().await.unwrap();
    sim.shutdown().await.unwrap();
}

#[tokio::test]
async fn bacnet_public_database_updates_preserve_priority_but_do_not_dispatch_cov() {
    let sim = BacnetIpSimulator::start(BacnetIpSimulatorConfig::default()).await.unwrap();
    let target = sim.simulation_target();
    let point = sim.points()[0].clone();
    let mut client = session(&sim).await;
    cov(&mut *client, BacnetCommand::Subscribe { target: point.target.clone(), lifetime: 5, renew: false }).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    cov(&mut *client, BacnetCommand::Notifications).await;
    target.apply(&point, DataValue::Float(33.)).await.unwrap();
    assert_eq!(read(&mut *client, &point.target).await, DataValue::Float(33.));
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!cov(&mut *client, BacnetCommand::Notifications).await.properties.iter()
        .any(|p| p.value == Some(DataValue::Float(33.))), "Requalify native notifications if upstream adds a public path");
    write(&mut *client, DataValue::Float(60.)).await;
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if cov(&mut *client, BacnetCommand::Notifications).await.properties.iter().any(|p| p.value == Some(DataValue::Float(60.))) { break; }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }).await.unwrap();
    target.apply(&point, DataValue::Float(44.)).await.unwrap();
    assert_eq!(target.read(&point).await.unwrap().unwrap().value, DataValue::Float(60.));
    write(&mut *client, DataValue::Null).await;
    assert_eq!(read(&mut *client, &point.target).await, DataValue::Float(44.));
    client.disconnect().await.unwrap();
    sim.shutdown().await.unwrap();
}
