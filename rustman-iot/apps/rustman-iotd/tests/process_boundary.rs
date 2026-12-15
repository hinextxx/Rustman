use std::collections::BTreeMap;
use std::time::Duration;

use rustman_iot_api::{
    BackendCommand, BackendResult, ConnectionOptions, DataValue, Endpoint, OperationKind,
    OperationRequest, ProtocolId, SimulatorDataPoint, SimulatorEventKind, SimulatorPointAccess,
    SimulatorProfile,
};
use rustman_iot_client::ChildBackendClient;

#[tokio::test]
async fn child_client_launches_and_gracefully_stops_backend() {
    let mut client = ChildBackendClient::spawn(env!("CARGO_BIN_EXE_rustman-iotd"))
        .expect("launch backend process");

    let result = client
        .request(BackendCommand::ListProtocols)
        .await
        .expect("list protocols");
    assert_eq!(
        result,
        BackendResult::Protocols(vec![
            ProtocolId::BacnetIp,
            ProtocolId::Dlt645,
            ProtocolId::EthernetIp,
            ProtocolId::Iec104,
            ProtocolId::MitsubishiMc,
            ProtocolId::ModbusRtu,
            ProtocolId::ModbusTcp,
            ProtocolId::OmronFins,
            ProtocolId::OpcUa,
            ProtocolId::SiemensS7,
            ProtocolId::Snmp,
        ])
    );

    round_trip_modbus(&mut client).await;
    assert_modbus_restart_restores_seed(&mut client).await;

    round_trip_opcua(&mut client).await;
    round_trip_ethernet_ip(&mut client).await;
    round_trip_bacnet_ip(&mut client).await;
    round_trip_siemens_s7(&mut client).await;
    round_trip_omron_fins(&mut client).await;
    round_trip_mitsubishi_mc(&mut client).await;

    client.shutdown().await.expect("shutdown backend process");
}

async fn round_trip_modbus(client: &mut ChildBackendClient) {
    let simulator = client
        .request(BackendCommand::StartConfiguredSimulator {
            profile: simulator_profile(
                ProtocolId::ModbusTcp,
                BTreeMap::from([("memory_size".into(), DataValue::Unsigned(128))]),
                configured_point("holding:0", "uint16", DataValue::Unsigned(41)),
            ),
        })
        .await
        .expect("start simulator");
    let BackendResult::SimulatorStarted(simulator) = simulator else {
        panic!("unexpected simulator result");
    };

    let connected = client
        .request(BackendCommand::Connect {
            protocol: ProtocolId::ModbusTcp,
            options: ConnectionOptions::new(
                Endpoint::new(simulator.endpoint.host.clone(), simulator.endpoint.port),
                Duration::from_secs(1),
            ),
        })
        .await
        .expect("connect simulator");
    let BackendResult::Connected { session_id } = connected else {
        panic!("unexpected connect result");
    };

    let initial = client
        .request(BackendCommand::Execute {
            session_id: session_id.clone(),
            request: OperationRequest {
                operation: OperationKind::Read,
                target: "holding:0".to_string(),
                quantity: Some(1),
                value: None,
                options: BTreeMap::new(),
            },
        })
        .await
        .expect("read configured Modbus value through process boundary");
    let BackendResult::Operation(initial) = initial else {
        panic!("unexpected initial Modbus read result");
    };
    assert_eq!(
        initial.value,
        DataValue::List(vec![DataValue::Unsigned(41)])
    );

    let write = client
        .request(BackendCommand::Execute {
            session_id: session_id.clone(),
            request: OperationRequest {
                operation: OperationKind::Write,
                target: "holding:0".to_string(),
                quantity: None,
                value: Some(DataValue::List(vec![DataValue::Unsigned(42)])),
                options: BTreeMap::new(),
            },
        })
        .await
        .expect("write register list through process boundary");
    let BackendResult::Operation(write) = write else {
        panic!("unexpected write result");
    };
    assert_eq!(write.value, DataValue::List(vec![DataValue::Unsigned(42)]));

    let traffic = client
        .request(BackendCommand::ListSimulatorEvents {
            simulator_id: simulator.id.clone(),
            after_sequence: 0,
            limit: 100,
        })
        .await
        .expect("list simulator traffic through process boundary");
    let BackendResult::SimulatorEvents(traffic) = traffic else {
        panic!("unexpected simulator traffic result");
    };
    assert!(traffic
        .iter()
        .any(|event| event.kind == SimulatorEventKind::Request && !event.summary.is_empty()));

    client
        .request(BackendCommand::Disconnect { session_id })
        .await
        .expect("disconnect simulator");
    client
        .request(BackendCommand::StopSimulator {
            simulator_id: simulator.id,
        })
        .await
        .expect("stop simulator");
}

async fn assert_modbus_restart_restores_seed(client: &mut ChildBackendClient) {
    let simulator = client
        .request(BackendCommand::StartConfiguredSimulator {
            profile: simulator_profile(
                ProtocolId::ModbusTcp,
                BTreeMap::from([("memory_size".into(), DataValue::Unsigned(128))]),
                configured_point("holding:0", "uint16", DataValue::Unsigned(41)),
            ),
        })
        .await
        .expect("restart configured Modbus simulator");
    let BackendResult::SimulatorStarted(simulator) = simulator else {
        panic!("unexpected restarted Modbus simulator result");
    };
    let connected = client
        .request(BackendCommand::Connect {
            protocol: ProtocolId::ModbusTcp,
            options: ConnectionOptions::new(simulator.endpoint.clone(), Duration::from_secs(1)),
        })
        .await
        .expect("connect restarted Modbus simulator");
    let BackendResult::Connected { session_id } = connected else {
        panic!("unexpected restarted Modbus connection result");
    };
    let read = client
        .request(BackendCommand::Execute {
            session_id: session_id.clone(),
            request: OperationRequest {
                operation: OperationKind::Read,
                target: "holding:0".into(),
                quantity: Some(1),
                value: None,
                options: BTreeMap::new(),
            },
        })
        .await
        .expect("read Modbus seed after restart");
    let BackendResult::Operation(read) = read else {
        panic!("unexpected restarted Modbus read result");
    };
    assert_eq!(read.value, DataValue::List(vec![DataValue::Unsigned(41)]));

    client
        .request(BackendCommand::Disconnect { session_id })
        .await
        .expect("disconnect restarted Modbus simulator");
    client
        .request(BackendCommand::StopSimulator {
            simulator_id: simulator.id,
        })
        .await
        .expect("stop restarted Modbus simulator");
}

async fn round_trip_mitsubishi_mc(client: &mut ChildBackendClient) {
    let simulator = client
        .request(BackendCommand::StartConfiguredSimulator {
            profile: simulator_profile(
                ProtocolId::MitsubishiMc,
                BTreeMap::from([("memory_points".into(), DataValue::Unsigned(256))]),
                configured_point("D110", "int32", DataValue::Signed(-2_025)),
            ),
        })
        .await
        .expect("start Mitsubishi MC simulator");
    let BackendResult::SimulatorStarted(simulator) = simulator else {
        panic!("unexpected Mitsubishi MC simulator result");
    };
    let connected = client
        .request(BackendCommand::Connect {
            protocol: ProtocolId::MitsubishiMc,
            options: ConnectionOptions::new(simulator.endpoint.clone(), Duration::from_secs(2)),
        })
        .await
        .expect("connect Mitsubishi MC simulator");
    let BackendResult::Connected { session_id } = connected else {
        panic!("unexpected Mitsubishi MC connection result");
    };

    let initial = client
        .request(BackendCommand::Execute {
            session_id: session_id.clone(),
            request: OperationRequest {
                operation: OperationKind::Read,
                target: "D110".into(),
                quantity: Some(1),
                value: None,
                options: BTreeMap::from([("data_type".into(), DataValue::Text("int32".into()))]),
            },
        })
        .await
        .expect("read configured Mitsubishi MC value through process boundary");
    let BackendResult::Operation(initial) = initial else {
        panic!("unexpected initial Mitsubishi MC read result");
    };
    assert_eq!(initial.value, DataValue::Signed(-2_025));

    client
        .request(BackendCommand::Execute {
            session_id: session_id.clone(),
            request: OperationRequest {
                operation: OperationKind::Write,
                target: "D110".into(),
                quantity: None,
                value: Some(DataValue::Signed(-2_026)),
                options: BTreeMap::from([("data_type".into(), DataValue::Text("int32".into()))]),
            },
        })
        .await
        .expect("write Mitsubishi MC value through process boundary");
    let read = client
        .request(BackendCommand::Execute {
            session_id: session_id.clone(),
            request: OperationRequest {
                operation: OperationKind::Read,
                target: "D110".into(),
                quantity: Some(1),
                value: None,
                options: BTreeMap::from([("data_type".into(), DataValue::Text("int32".into()))]),
            },
        })
        .await
        .expect("read Mitsubishi MC value through process boundary");
    let BackendResult::Operation(read) = read else {
        panic!("unexpected Mitsubishi MC read result");
    };
    assert_eq!(read.value, DataValue::Signed(-2_026));
    assert_eq!(read.diagnostics[0].raw[0..2], [0x50, 0x00]);

    assert_simulator_traffic(client, &simulator.id, "Mitsubishi MC", true).await;

    client
        .request(BackendCommand::Disconnect { session_id })
        .await
        .expect("disconnect Mitsubishi MC simulator");
    client
        .request(BackendCommand::StopSimulator {
            simulator_id: simulator.id,
        })
        .await
        .expect("stop Mitsubishi MC simulator");
}

async fn round_trip_omron_fins(client: &mut ChildBackendClient) {
    let simulator = client
        .request(BackendCommand::StartConfiguredSimulator {
            profile: simulator_profile(
                ProtocolId::OmronFins,
                BTreeMap::from([("memory_words".into(), DataValue::Unsigned(256))]),
                configured_point("D110", "uint32", DataValue::Unsigned(4_320)),
            ),
        })
        .await
        .expect("start Omron FINS simulator");
    let BackendResult::SimulatorStarted(simulator) = simulator else {
        panic!("unexpected Omron FINS simulator result");
    };
    let mut endpoint = simulator.endpoint.clone();
    endpoint.options.insert("word_order".into(), "ABCD".into());
    let connected = client
        .request(BackendCommand::Connect {
            protocol: ProtocolId::OmronFins,
            options: ConnectionOptions::new(endpoint, Duration::from_secs(2)),
        })
        .await
        .expect("connect Omron FINS simulator");
    let BackendResult::Connected { session_id } = connected else {
        panic!("unexpected Omron FINS connection result");
    };

    let initial = client
        .request(BackendCommand::Execute {
            session_id: session_id.clone(),
            request: OperationRequest {
                operation: OperationKind::Read,
                target: "D110".into(),
                quantity: Some(1),
                value: None,
                options: BTreeMap::from([("data_type".into(), DataValue::Text("uint32".into()))]),
            },
        })
        .await
        .expect("read configured Omron FINS value through process boundary");
    let BackendResult::Operation(initial) = initial else {
        panic!("unexpected initial Omron FINS read result");
    };
    assert_eq!(initial.value, DataValue::Unsigned(4_320));

    client
        .request(BackendCommand::Execute {
            session_id: session_id.clone(),
            request: OperationRequest {
                operation: OperationKind::Write,
                target: "D110".into(),
                quantity: None,
                value: Some(DataValue::Unsigned(4_321)),
                options: BTreeMap::from([("data_type".into(), DataValue::Text("uint32".into()))]),
            },
        })
        .await
        .expect("write Omron FINS value through process boundary");
    let read = client
        .request(BackendCommand::Execute {
            session_id: session_id.clone(),
            request: OperationRequest {
                operation: OperationKind::Read,
                target: "D110".into(),
                quantity: Some(1),
                value: None,
                options: BTreeMap::from([("data_type".into(), DataValue::Text("uint32".into()))]),
            },
        })
        .await
        .expect("read Omron FINS value through process boundary");
    let BackendResult::Operation(read) = read else {
        panic!("unexpected Omron FINS read result");
    };
    assert_eq!(read.value, DataValue::Unsigned(4_321));

    assert_simulator_traffic(client, &simulator.id, "Omron FINS", true).await;

    client
        .request(BackendCommand::Disconnect { session_id })
        .await
        .expect("disconnect Omron FINS simulator");
    client
        .request(BackendCommand::StopSimulator {
            simulator_id: simulator.id,
        })
        .await
        .expect("stop Omron FINS simulator");
}

async fn round_trip_siemens_s7(client: &mut ChildBackendClient) {
    let simulator = client
        .request(BackendCommand::StartConfiguredSimulator {
            profile: simulator_profile(
                ProtocolId::SiemensS7,
                BTreeMap::from([("memory_size".into(), DataValue::Unsigned(256))]),
                configured_point("DB1.DBD12", "int32", DataValue::Signed(-2_025)),
            ),
        })
        .await
        .expect("start Siemens S7 simulator");
    let BackendResult::SimulatorStarted(simulator) = simulator else {
        panic!("unexpected Siemens S7 simulator result");
    };
    let connected = client
        .request(BackendCommand::Connect {
            protocol: ProtocolId::SiemensS7,
            options: ConnectionOptions::new(simulator.endpoint.clone(), Duration::from_secs(2)),
        })
        .await
        .expect("connect Siemens S7 simulator");
    let BackendResult::Connected { session_id } = connected else {
        panic!("unexpected Siemens S7 connection result");
    };

    let initial = client
        .request(BackendCommand::Execute {
            session_id: session_id.clone(),
            request: OperationRequest {
                operation: OperationKind::Read,
                target: "DB1.DBD12".into(),
                quantity: Some(1),
                value: None,
                options: BTreeMap::from([("data_type".into(), DataValue::Text("int32".into()))]),
            },
        })
        .await
        .expect("read configured Siemens S7 value through process boundary");
    let BackendResult::Operation(initial) = initial else {
        panic!("unexpected initial Siemens S7 read result");
    };
    assert_eq!(initial.value, DataValue::Signed(-2_025));

    client
        .request(BackendCommand::Execute {
            session_id: session_id.clone(),
            request: OperationRequest {
                operation: OperationKind::Write,
                target: "DB1.DBD12".into(),
                quantity: None,
                value: Some(DataValue::Signed(-2026)),
                options: BTreeMap::from([("data_type".into(), DataValue::Text("int32".into()))]),
            },
        })
        .await
        .expect("write Siemens S7 value through process boundary");
    let read = client
        .request(BackendCommand::Execute {
            session_id: session_id.clone(),
            request: OperationRequest {
                operation: OperationKind::Read,
                target: "DB1.DBD12".into(),
                quantity: Some(1),
                value: None,
                options: BTreeMap::from([("data_type".into(), DataValue::Text("int32".into()))]),
            },
        })
        .await
        .expect("read Siemens S7 value through process boundary");
    let BackendResult::Operation(read) = read else {
        panic!("unexpected Siemens S7 read result");
    };
    assert_eq!(read.value, DataValue::Signed(-2026));

    assert_simulator_traffic(client, &simulator.id, "Siemens S7", false).await;

    client
        .request(BackendCommand::Disconnect { session_id })
        .await
        .expect("disconnect Siemens S7 simulator");
    client
        .request(BackendCommand::StopSimulator {
            simulator_id: simulator.id,
        })
        .await
        .expect("stop Siemens S7 simulator");
}

async fn round_trip_bacnet_ip(client: &mut ChildBackendClient) {
    let simulator = client
        .request(BackendCommand::StartConfiguredSimulator {
            profile: simulator_profile(
                ProtocolId::BacnetIp,
                BTreeMap::from([("device_instance".into(), DataValue::Unsigned(389_001))]),
                configured_point(
                    "integer-value:1/present-value",
                    "signed",
                    DataValue::Signed(92),
                ),
            ),
        })
        .await
        .expect("start BACnet/IP simulator");
    let BackendResult::SimulatorStarted(simulator) = simulator else {
        panic!("unexpected BACnet/IP simulator result");
    };
    let connected = client
        .request(BackendCommand::Connect {
            protocol: ProtocolId::BacnetIp,
            options: ConnectionOptions::new(simulator.endpoint.clone(), Duration::from_secs(2)),
        })
        .await
        .expect("connect BACnet/IP simulator");
    let BackendResult::Connected { session_id } = connected else {
        panic!("unexpected BACnet/IP connection result");
    };

    let initial = client
        .request(BackendCommand::Execute {
            session_id: session_id.clone(),
            request: OperationRequest {
                operation: OperationKind::Read,
                target: "integer-value:1/present-value".into(),
                quantity: None,
                value: None,
                options: BTreeMap::new(),
            },
        })
        .await
        .expect("read configured BACnet/IP value through process boundary");
    let BackendResult::Operation(initial) = initial else {
        panic!("unexpected initial BACnet/IP read result");
    };
    assert_eq!(initial.value, DataValue::Signed(92));

    client
        .request(BackendCommand::Execute {
            session_id: session_id.clone(),
            request: OperationRequest {
                operation: OperationKind::Write,
                target: "integer-value:1/present-value".into(),
                quantity: None,
                value: Some(DataValue::Signed(93)),
                options: BTreeMap::from([
                    ("data_type".into(), DataValue::Text("signed".into())),
                    ("priority".into(), DataValue::Unsigned(16)),
                ]),
            },
        })
        .await
        .expect("write BACnet/IP value through process boundary");
    let read = client
        .request(BackendCommand::Execute {
            session_id: session_id.clone(),
            request: OperationRequest {
                operation: OperationKind::Read,
                target: "integer-value:1/present-value".into(),
                quantity: None,
                value: None,
                options: BTreeMap::new(),
            },
        })
        .await
        .expect("read BACnet/IP value through process boundary");
    let BackendResult::Operation(read) = read else {
        panic!("unexpected BACnet/IP read result");
    };
    assert_eq!(read.value, DataValue::Signed(93));

    client
        .request(BackendCommand::Disconnect { session_id })
        .await
        .expect("disconnect BACnet/IP simulator");
    client
        .request(BackendCommand::StopSimulator {
            simulator_id: simulator.id,
        })
        .await
        .expect("stop BACnet/IP simulator");
}

async fn round_trip_ethernet_ip(client: &mut ChildBackendClient) {
    let simulator = client
        .request(BackendCommand::StartConfiguredSimulator {
            profile: simulator_profile(
                ProtocolId::EthernetIp,
                BTreeMap::new(),
                configured_point("Counter", "dint", DataValue::Signed(87)),
            ),
        })
        .await
        .expect("start EtherNet/IP simulator");
    let BackendResult::SimulatorStarted(simulator) = simulator else {
        panic!("unexpected EtherNet/IP simulator result");
    };
    let connected = client
        .request(BackendCommand::Connect {
            protocol: ProtocolId::EthernetIp,
            options: ConnectionOptions::new(simulator.endpoint.clone(), Duration::from_secs(5)),
        })
        .await
        .expect("connect EtherNet/IP simulator");
    let BackendResult::Connected { session_id } = connected else {
        panic!("unexpected EtherNet/IP connection result");
    };

    let initial = client
        .request(BackendCommand::Execute {
            session_id: session_id.clone(),
            request: OperationRequest {
                operation: OperationKind::Read,
                target: "Counter".into(),
                quantity: None,
                value: None,
                options: BTreeMap::new(),
            },
        })
        .await
        .expect("read configured EtherNet/IP value through process boundary");
    let BackendResult::Operation(initial) = initial else {
        panic!("unexpected initial EtherNet/IP read result");
    };
    assert_eq!(initial.value, DataValue::Signed(87));

    client
        .request(BackendCommand::Execute {
            session_id: session_id.clone(),
            request: OperationRequest {
                operation: OperationKind::Write,
                target: "Counter".into(),
                quantity: None,
                value: Some(DataValue::Signed(88)),
                options: BTreeMap::from([("data_type".into(), DataValue::Text("dint".into()))]),
            },
        })
        .await
        .expect("write EtherNet/IP value through process boundary");
    let read = client
        .request(BackendCommand::Execute {
            session_id: session_id.clone(),
            request: OperationRequest {
                operation: OperationKind::Read,
                target: "Counter".into(),
                quantity: None,
                value: None,
                options: BTreeMap::new(),
            },
        })
        .await
        .expect("read EtherNet/IP value through process boundary");
    let BackendResult::Operation(read) = read else {
        panic!("unexpected EtherNet/IP read result");
    };
    assert_eq!(read.value, DataValue::Signed(88));

    assert_simulator_traffic(client, &simulator.id, "EtherNet/IP", true).await;

    client
        .request(BackendCommand::Disconnect { session_id })
        .await
        .expect("disconnect EtherNet/IP simulator");
    client
        .request(BackendCommand::StopSimulator {
            simulator_id: simulator.id,
        })
        .await
        .expect("stop EtherNet/IP simulator");
}

async fn round_trip_opcua(client: &mut ChildBackendClient) {
    let simulator = client
        .request(BackendCommand::StartConfiguredSimulator {
            profile: simulator_profile(
                ProtocolId::OpcUa,
                BTreeMap::new(),
                configured_point("counter", "uint64", DataValue::Unsigned(72)),
            ),
        })
        .await
        .expect("start OPC UA simulator");
    let BackendResult::SimulatorStarted(simulator) = simulator else {
        panic!("unexpected OPC UA simulator result");
    };
    let namespace = simulator
        .endpoint
        .options
        .get("namespace_index")
        .expect("namespace index");
    let target = format!("ns={namespace};s=counter");
    let connected = client
        .request(BackendCommand::Connect {
            protocol: ProtocolId::OpcUa,
            options: ConnectionOptions::new(simulator.endpoint.clone(), Duration::from_secs(5)),
        })
        .await
        .expect("connect OPC UA simulator");
    let BackendResult::Connected { session_id } = connected else {
        panic!("unexpected OPC UA connection result");
    };

    let initial = client
        .request(BackendCommand::Execute {
            session_id: session_id.clone(),
            request: OperationRequest {
                operation: OperationKind::Read,
                target: target.clone(),
                quantity: None,
                value: None,
                options: BTreeMap::new(),
            },
        })
        .await
        .expect("read configured OPC UA value through process boundary");
    let BackendResult::Operation(initial) = initial else {
        panic!("unexpected initial OPC UA read result");
    };
    assert_eq!(initial.value, DataValue::Unsigned(72));

    client
        .request(BackendCommand::Execute {
            session_id: session_id.clone(),
            request: OperationRequest {
                operation: OperationKind::Write,
                target: target.clone(),
                quantity: None,
                value: Some(DataValue::Unsigned(73)),
                options: BTreeMap::from([("data_type".into(), DataValue::Text("uint64".into()))]),
            },
        })
        .await
        .expect("write OPC UA value through process boundary");
    let read = client
        .request(BackendCommand::Execute {
            session_id: session_id.clone(),
            request: OperationRequest {
                operation: OperationKind::Read,
                target,
                quantity: None,
                value: None,
                options: BTreeMap::new(),
            },
        })
        .await
        .expect("read OPC UA value through process boundary");
    let BackendResult::Operation(read) = read else {
        panic!("unexpected OPC UA read result");
    };
    assert_eq!(read.value, DataValue::Unsigned(73));

    client
        .request(BackendCommand::Disconnect { session_id })
        .await
        .expect("disconnect OPC UA simulator");
    client
        .request(BackendCommand::StopSimulator {
            simulator_id: simulator.id,
        })
        .await
        .expect("stop OPC UA simulator");
}

fn simulator_profile(
    protocol: ProtocolId,
    options: BTreeMap<String, DataValue>,
    point: SimulatorDataPoint,
) -> SimulatorProfile {
    SimulatorProfile {
        protocol,
        bind: "127.0.0.1:0".into(),
        options,
        devices: Vec::new(),
        points: vec![point],
    }
}

fn configured_point(target: &str, data_type: &str, value: DataValue) -> SimulatorDataPoint {
    SimulatorDataPoint::new(
        "acceptance-point",
        "",
        "Acceptance point",
        target,
        data_type,
        value,
        SimulatorPointAccess::ReadWrite,
    )
}

async fn assert_simulator_traffic(
    client: &mut ChildBackendClient,
    simulator_id: &str,
    protocol: &str,
    expects_response_frames: bool,
) {
    let traffic = client
        .request(BackendCommand::ListSimulatorEvents {
            simulator_id: simulator_id.to_string(),
            after_sequence: 0,
            limit: 100,
        })
        .await
        .unwrap_or_else(|error| panic!("list {protocol} simulator traffic: {error}"));
    let BackendResult::SimulatorEvents(traffic) = traffic else {
        panic!("unexpected {protocol} simulator traffic result");
    };
    assert!(
        traffic
            .iter()
            .any(|event| event.kind == SimulatorEventKind::Request),
        "{protocol} simulator did not expose request traffic"
    );
    if expects_response_frames {
        assert!(
            traffic
                .iter()
                .any(|event| event.kind == SimulatorEventKind::Response),
            "{protocol} simulator did not expose response traffic"
        );
    }
}
