#![cfg(unix)]
use rustman_iot_api::{
    BackendCommand, BackendResult, ConnectionOptions, DataValue, Endpoint, OperationKind,
    OperationRequest, ProtocolId, SerialSettings, SimulatorDataPoint, SimulatorPointAccess,
    SimulatorProfile,
};
use rustman_iot_client::ChildBackendClient;
use rustman_serial::test_support::SocatPair;
use std::{collections::BTreeMap, time::Duration};

#[tokio::test]
#[ignore = "Requires owned socat PTYs; run verify-serial.sh"]
async fn rtu_socat_process_preserves_virtual_mode_and_exchanges_registers() {
    let pair = SocatPair::spawn();
    let serial = |second| {
        SerialSettings::from_options(&BTreeMap::from([
            ("device".into(), pair.config(second).device),
            ("virtual_port".into(), "true".into()),
            ("parity".into(), "None".into()),
        ]))
        .unwrap()
    };
    let mut backend = ChildBackendClient::spawn(env!("CARGO_BIN_EXE_rustman-iotd")).unwrap();
    let server = serial(false);
    let BackendResult::SimulatorStarted(simulator) = backend
        .request(BackendCommand::StartConfiguredSimulator {
            profile: SimulatorProfile {
                protocol: ProtocolId::ModbusRtu,
                bind: server.device.clone(),
                options: server
                    .options()
                    .into_iter()
                    .map(|(key, value)| (key, DataValue::Text(value)))
                    .collect(),
                devices: Vec::new(),
                points: vec![SimulatorDataPoint::new(
                    "point",
                    "",
                    "Point",
                    "holding:0",
                    "uint16",
                    DataValue::Unsigned(41),
                    SimulatorPointAccess::ReadWrite,
                )],
            },
        })
        .await
        .unwrap()
    else {
        panic!("expected running RTU simulator")
    };
    assert_eq!(simulator.endpoint.options["virtual_port"], "true");
    let mut endpoint = Endpoint::new("", 0);
    endpoint.options = serial(true).options();
    let BackendResult::Connected { session_id } = backend
        .request(BackendCommand::Connect {
            protocol: ProtocolId::ModbusRtu,
            options: ConnectionOptions::new(endpoint, Duration::from_secs(2)),
        })
        .await
        .unwrap()
    else {
        panic!("expected connected RTU client")
    };
    for (operation, value, expected) in [
        (OperationKind::Read, None, 41),
        (
            OperationKind::Write,
            Some(DataValue::List(vec![DataValue::Unsigned(73)])),
            73,
        ),
        (OperationKind::Read, None, 73),
    ] {
        let BackendResult::Operation(result) = backend
            .request(BackendCommand::Execute {
                session_id: session_id.clone(),
                request: OperationRequest {
                    operation,
                    target: "holding:0".into(),
                    quantity: Some(1),
                    value,
                    options: BTreeMap::new(),
                },
            })
            .await
            .unwrap()
        else {
            panic!("expected operation result")
        };
        assert_eq!(
            result.value,
            DataValue::List(vec![DataValue::Unsigned(expected)])
        );
    }
    backend
        .request(BackendCommand::Disconnect { session_id })
        .await
        .unwrap();
    backend
        .request(BackendCommand::StopSimulator {
            simulator_id: simulator.id,
        })
        .await
        .unwrap();
    backend.shutdown().await.unwrap();
}
