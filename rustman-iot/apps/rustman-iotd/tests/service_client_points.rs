use rustman_iot_api::{BackendCommand, BackendResult, ConnectionOptions, DataValue, ProtocolId,
    SimulatorDataPoint, SimulatorDevice, SimulatorPointAccess, SimulatorProfile};
#[path = "../../../test-support/service_points.rs"]
mod service_points;
use service_points::client_list_from_service;
use rustman_iot_client::ChildBackendClient;
use std::time::Duration;

#[tokio::test]
async fn service_client_point_lists_read_real_adapter_values_without_writes() {
    let mut client = ChildBackendClient::spawn(env!("CARGO_BIN_EXE_rustman-iotd")).unwrap();
    for (protocol, address, kind, value) in [
        (ProtocolId::ModbusTcp, "holding:100", "uint32", DataValue::Unsigned(0x1234_5678)),
        (ProtocolId::OmronFins, "D100", "uint32", DataValue::Unsigned(0x1234_5678)),
        (ProtocolId::MitsubishiMc, "D100", "uint32", DataValue::Unsigned(0x1234_5678)),
        (ProtocolId::SiemensS7, "DB1.DBD0", "uint32", DataValue::Unsigned(0x1234_5678)),
        (ProtocolId::EthernetIp, "Counter", "dint", DataValue::Signed(717)),
    ] {
        let mut definition = SimulatorDataPoint::new("source", "1", "Counter", address, kind, value.clone(), SimulatorPointAccess::ReadWrite);
        if protocol == ProtocolId::OmronFins {
            definition.options.insert("word_order".into(), DataValue::Text("DCBA".into()));
        }
        let mut profile = SimulatorProfile::new(protocol.clone(), "127.0.0.1:0");
        let mut device = SimulatorDevice::new("1", "Device");
        device.options.insert("unit_id".into(), DataValue::Unsigned(1));
        profile.devices.push(device); profile.points.push(definition);
        let preview = client_list_from_service(protocol.clone(), "client".into(), "Client".into(), &profile.points).unwrap();
        let BackendResult::SimulatorStarted(service) = client.request(BackendCommand::StartConfiguredSimulator { profile }).await.unwrap() else { panic!("service") };
        let BackendResult::Connected { session_id } = client.request(BackendCommand::Connect { protocol: protocol.clone(),
            options: ConnectionOptions::new(service.endpoint, Duration::from_secs(2)) }).await.unwrap() else { panic!("connection") };
        let point = &preview.list.points[0];
        let request = point.read_request(&protocol).unwrap();
        assert_eq!(request.operation, rustman_iot_api::OperationKind::Read);
        let BackendResult::Operation(response) = client.request(BackendCommand::Execute { session_id: session_id.clone(), request }).await.unwrap() else { panic!("read") };
        let expected = if protocol == ProtocolId::ModbusTcp { DataValue::List(vec![value]) } else { value };
        assert_eq!(point.decode(&protocol, &response.value).unwrap(), expected, "{protocol:?}");
        client.request(BackendCommand::Disconnect { session_id }).await.unwrap();
        client.request(BackendCommand::StopSimulator { simulator_id: service.id }).await.unwrap();
    }
    client.shutdown().await.unwrap();
}

#[tokio::test]
async fn service_256_point_snapshot_is_bounded_and_controls_remain_responsive() {
    use rustman_iot_api::simulation::{SimulationRule, SimulationAction, SimulationControl, SimulationPhase};
    let mut client = ChildBackendClient::spawn(env!("CARGO_BIN_EXE_rustman-iotd")).unwrap();
    let mut profile = SimulatorProfile::new(ProtocolId::ModbusTcp, "127.0.0.1:0");
    for i in 0..256 {
        let mut p = SimulatorDataPoint::new(format!("p{i}"), "", format!("Point {i}"), format!("coil:{i}"),
            "bool", DataValue::Boolean(false), SimulatorPointAccess::ReadWrite);
        if i % 2 == 1 { p.simulation = SimulationRule::Toggle { interval_ms: 100 }; }
        profile.points.push(p);
    }
    let BackendResult::SimulatorStarted(service) = client.request(BackendCommand::StartConfiguredSimulator { profile }).await.unwrap() else { panic!("service") };
    let BackendResult::SimulationSnapshot(initial) = client.request(BackendCommand::GetSimulationSnapshot { simulator_id: service.id.clone() }).await.unwrap() else { panic!("snapshot") };
    let size = serde_json::to_vec(&initial).unwrap().len();
    assert!(size < 256 * 1024);
    let started = std::time::Instant::now();
    let BackendResult::SimulationControlled(result) = client.request(BackendCommand::ControlSimulation { simulator_id: service.id.clone(), control: SimulationControl {
        instance_id: initial.instance_id, revision: initial.revision, action: SimulationAction::Start,
        point_ids: (1..256).step_by(2).map(|i| format!("p{i}")).collect(),
    } }).await.unwrap() else { panic!("control") };
    assert_eq!(result.failures.len(), 0);
    assert_eq!(result.snapshot.points.iter().filter(|p| p.phase == SimulationPhase::Running).count(), 128);
    eprintln!("Real worker: 256-point snapshot {size} bytes; start acknowledgment {:?}", started.elapsed());
    tokio::time::timeout(Duration::from_secs(2), client.request(BackendCommand::StopSimulator { simulator_id: service.id })).await.unwrap().unwrap();
    client.shutdown().await.unwrap();
}
