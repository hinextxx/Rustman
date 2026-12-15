#![cfg(unix)]
#[path = "../../../test-support/service_points.rs"]
mod service_points;
use rustman_iot_api::simulation::{SimulationAction, SimulationControl, SimulationRule};
use rustman_iot_api::*;
use rustman_iot_runtime::ProtocolConnector;
use rustman_iot_simulator::simulation::SimulationRuntime;
use rustman_protocol_modbus::{
    ModbusRtuConnector, ModbusRtuSimulator, ModbusScenario, ModbusSimulatorConfig,
};
use rustman_serial::{open, test_support::SocatPair};
use std::{collections::BTreeMap, time::Duration};
fn settings(pair: &SocatPair, second: bool) -> SerialSettings {
    SerialSettings::from_options(&BTreeMap::from([
        ("device".into(), pair.config(second).device),
        ("parity".into(), "None".into()),
        ("virtual_port".into(), "true".into()),
    ]))
    .unwrap()
}
fn read() -> OperationRequest {
    OperationRequest {
        operation: OperationKind::Read,
        target: "holding:0".into(),
        quantity: Some(1),
        value: None,
        options: BTreeMap::new(),
    }
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "Requires owned socat PTYs; run verify-serial.sh"]
async fn rtu_socat_normal_open_read_write_and_release() {
    let pair = SocatPair::spawn();
    let mut scenario = ModbusScenario::default();
    scenario.holding_registers.insert(0, 42);
    let server = ModbusRtuSimulator::start(
        settings(&pair, true),
        ModbusSimulatorConfig {
            scenario,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let mut endpoint = Endpoint::new("", 0);
    endpoint.options = settings(&pair, false).options();
    let mut client = ModbusRtuConnector
        .connect(ConnectionOptions::new(endpoint, Duration::from_secs(2)))
        .await
        .unwrap();
    assert!(open(&pair.config(false)).is_err());
    assert!(open(&pair.config(true)).is_err());
    assert_eq!(
        client.execute(read()).await.unwrap().value,
        DataValue::List(vec![DataValue::Unsigned(42)])
    );
    let mut write = read();
    write.operation = OperationKind::Write;
    write.value = Some(DataValue::List(vec![DataValue::Unsigned(73)]));
    client.execute(write).await.unwrap();
    assert_eq!(
        client.execute(read()).await.unwrap().value,
        DataValue::List(vec![DataValue::Unsigned(73)])
    );
    client.disconnect().await.unwrap();
    server.shutdown().await.unwrap();
    drop(open(&pair.config(false)).unwrap());
    drop(open(&pair.config(true)).unwrap());
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "Requires owned socat PTYs; run verify-serial.sh"]
async fn rtu_socat_timeout_and_cancel_release_device() {
    let pair = SocatPair::spawn();
    let _peer = open(&pair.config(true)).unwrap();
    let mut endpoint = Endpoint::new("", 0);
    endpoint.options = settings(&pair, false).options();
    let mut client = ModbusRtuConnector
        .connect(ConnectionOptions::new(
            endpoint.clone(),
            Duration::from_millis(30),
        ))
        .await
        .unwrap();
    assert!(client.execute(read()).await.is_err());
    drop(open(&pair.config(false)).unwrap());
    let mut client = ModbusRtuConnector
        .connect(ConnectionOptions::new(endpoint, Duration::from_secs(5)))
        .await
        .unwrap();
    assert!(
        tokio::time::timeout(Duration::from_millis(30), client.execute(read()))
            .await
            .is_err()
    );
    drop(open(&pair.config(false)).unwrap());
}

async fn control(runtime: &SimulationRuntime, action: SimulationAction) {
    let snapshot = runtime.snapshot();
    let result = runtime
        .control(SimulationControl {
            instance_id: snapshot.instance_id,
            revision: snapshot.revision,
            point_ids: vec!["dynamic".into()],
            action,
        })
        .await
        .unwrap();
    assert!(result.failures.is_empty(), "{:?}", result.failures);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "Requires owned socat PTYs; run verify-serial.sh"]
#[allow(clippy::too_many_lines)] // Keep serial ownership and lifecycle assertions in one fixture.
async fn rtu_socat_simulation_pause_reset_unit_isolation_and_release() {
    let pair = SocatPair::spawn();
    let devices = vec![
        SimulatorDevice::new("1", "Dynamic"),
        SimulatorDevice::new("2", "Static"),
    ];
    let mut dynamic = SimulatorDataPoint::new(
        "dynamic",
        "1",
        "Counter",
        "holding:0",
        "uint16",
        DataValue::Unsigned(41),
        SimulatorPointAccess::ReadWrite,
    );
    let draft = rustman_iot_application::definitions::PointDefinition {
        id: dynamic.id.clone(), device_id: "1".into(), target: "holding:0".into(),
        value: "41".into(), ..Default::default()
    };
    let authored = rustman_iot_application::definitions::patched(
        &[draft], &std::collections::HashSet::from([dynamic.id.clone()]),
        &rustman_iot_application::definitions::Patch {
            simulation: Some(SimulationRule::Sequence {
                interval_ms: 100, values: vec!["42".into(), "43".into()], repeat: true,
            }), ..Default::default()
        }, "modbus",
    ).unwrap();
    dynamic.simulation = authored[0].simulation.clone();
    let points = vec![
        dynamic,
        SimulatorDataPoint::new(
            "static",
            "2",
            "Sentinel",
            "holding:0",
            "uint16",
            DataValue::Unsigned(99),
            SimulatorPointAccess::ReadWrite,
        ),
    ];
    let server = ModbusRtuSimulator::start(
        settings(&pair, true),
        ModbusSimulatorConfig {
            points: points.clone(),
            devices: devices.clone(),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let client_points = service_points::client_list_from_service(
        ProtocolId::ModbusRtu, "paired-client".into(), "Paired RTU client".into(), &points).unwrap().list;
    let runtime =
        SimulationRuntime::spawn(points, server.simulation_target(&devices).unwrap()).unwrap();
    let mut endpoint = Endpoint::new("", 0);
    endpoint.options = settings(&pair, false).options();
    let mut client = ModbusRtuConnector
        .connect(ConnectionOptions::new(endpoint, Duration::from_secs(2)))
        .await
        .unwrap();
    for (point, expected) in client_points.points.iter().zip([41, 99]) {
        let response = client.execute(point.read_request(&ProtocolId::ModbusRtu).unwrap()).await.unwrap();
        assert_eq!(point.decode(&ProtocolId::ModbusRtu, &response.value).unwrap(), DataValue::List(vec![DataValue::Unsigned(expected)]));
    }
    let value = |n| DataValue::List(vec![DataValue::Unsigned(n)]);
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert_eq!(client.execute(read()).await.unwrap().value, value(41));
    control(&runtime, SimulationAction::Start).await;
    tokio::time::timeout(Duration::from_secs(2), async {
        while client.execute(read()).await.unwrap().value == value(41) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    control(&runtime, SimulationAction::Pause).await;
    let paused = client.execute(read()).await.unwrap().value;
    tokio::time::sleep(Duration::from_millis(250)).await;
    assert_eq!(client.execute(read()).await.unwrap().value, paused);
    let mut other_unit = read();
    other_unit
        .options
        .insert("unit_id".into(), DataValue::Unsigned(2));
    assert_eq!(client.execute(other_unit).await.unwrap().value, value(99));
    control(
        &runtime,
        SimulationAction::SetValue {
            value: DataValue::Unsigned(77),
        },
    )
    .await;
    assert_eq!(client.execute(read()).await.unwrap().value, value(77));
    control(&runtime, SimulationAction::Resume).await;
    tokio::time::timeout(Duration::from_secs(2), async {
        while client.execute(read()).await.unwrap().value == value(77) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    control(&runtime, SimulationAction::Pause).await;
    control(&runtime, SimulationAction::Reset).await;
    assert_eq!(client.execute(read()).await.unwrap().value, value(41));
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert_eq!(client.execute(read()).await.unwrap().value, value(41));
    runtime.shutdown().await.unwrap();
    client.disconnect().await.unwrap();
    server.shutdown().await.unwrap();
    drop(open(&pair.config(false)).unwrap());
    drop(open(&pair.config(true)).unwrap());
}
