use rustman_iot_api::{
    iec104::{Iec104Command, Iec104Snapshot},
    BackendCommand, BackendResult, ConnectionOptions, DataValue, OperationKind, ProtocolId,
    SimulatorDataPoint, SimulatorPointAccess, SimulatorProfile,
};
use rustman_iot_client::ChildBackendClient;
use std::time::Duration;

#[tokio::test]
async fn iec104_direct_control_reports_unverified_and_readback_across_daemon() {
    use rustman_iot_api::iec104::{Iec104Control, Iec104OperationState};
    let mut backend = ChildBackendClient::spawn(env!("CARGO_BIN_EXE_rustman-iotd")).unwrap();
    let mut profile = SimulatorProfile::new(ProtocolId::Iec104, "127.0.0.1:0");
    profile
        .options
        .insert("allow_controls".into(), DataValue::Boolean(true));
    profile.points.push(SimulatorDataPoint::new(
        "point",
        "",
        "Switch",
        "1:100",
        "bool",
        DataValue::Boolean(true),
        SimulatorPointAccess::ReadWrite,
    ));
    let BackendResult::SimulatorStarted(station) = backend
        .request(BackendCommand::StartConfiguredSimulator { profile })
        .await
        .unwrap()
    else {
        panic!("station result")
    };
    let mut endpoint = station.endpoint.clone();
    endpoint
        .options
        .insert("allow_controls".into(), "true".into());
    let BackendResult::Connected { session_id } = backend
        .request(BackendCommand::Connect {
            protocol: ProtocolId::Iec104,
            options: ConnectionOptions::new(endpoint, Duration::from_millis(700)),
        })
        .await
        .unwrap()
    else {
        panic!("session result")
    };
    let BackendResult::Operation(response) = backend
        .request(BackendCommand::Execute {
            session_id: session_id.clone(),
            request: Iec104Command::Control(Iec104Control::Single {
                ioa: 100,
                value: false,
            })
            .request(),
        })
        .await
        .unwrap()
    else {
        panic!("control result")
    };
    let snapshot = Iec104Snapshot::from_value(&response.value).unwrap();
    assert_eq!(
        snapshot.operation,
        Iec104OperationState::ConfirmedUnverified
    );
    assert!(!snapshot.connected());
    backend
        .request(BackendCommand::Disconnect { session_id })
        .await
        .unwrap();
    let BackendResult::Connected { session_id } = backend
        .request(BackendCommand::Connect {
            protocol: ProtocolId::Iec104,
            options: ConnectionOptions::new(station.endpoint, Duration::from_secs(2)),
        })
        .await
        .unwrap()
    else {
        panic!("reader result")
    };
    let BackendResult::Operation(response) = backend
        .request(BackendCommand::Execute {
            session_id: session_id.clone(),
            request: Iec104Command::Interrogate.request(),
        })
        .await
        .unwrap()
    else {
        panic!("readback result")
    };
    let snapshot = Iec104Snapshot::from_value(&response.value).unwrap();
    assert!(!snapshot.controls_enabled);
    assert_eq!(snapshot.points[0].value, DataValue::Boolean(false));
    backend
        .request(BackendCommand::Disconnect { session_id })
        .await
        .unwrap();
    backend
        .request(BackendCommand::StopSimulator {
            simulator_id: station.id,
        })
        .await
        .unwrap();
    backend.shutdown().await.unwrap();
}

#[tokio::test]
async fn iec104_station_and_read_only_session_cross_the_process_boundary() {
    let mut backend = ChildBackendClient::spawn(env!("CARGO_BIN_EXE_rustman-iotd")).unwrap();
    let mut profile = SimulatorProfile::new(ProtocolId::Iec104, "127.0.0.1:0");
    profile.options.insert("quality".into(), DataValue::Unsigned(128));
    profile.points.push(SimulatorDataPoint::new(
        "point",
        "",
        "Telemetry",
        "2:100",
        "int16",
        DataValue::Signed(-123),
        SimulatorPointAccess::ReadOnly,
    ));
    let BackendResult::SimulatorStarted(station) = backend
        .request(BackendCommand::StartConfiguredSimulator { profile })
        .await
        .unwrap()
    else {
        panic!("station result");
    };
    let mut endpoint = station.endpoint.clone();
    endpoint.options.insert("common_address".into(), "2".into());
    let BackendResult::Connected { session_id } = backend
        .request(BackendCommand::Connect {
            protocol: ProtocolId::Iec104,
            options: ConnectionOptions::new(endpoint, Duration::from_secs(2)),
        })
        .await
        .unwrap()
    else {
        panic!("connection result");
    };
    let BackendResult::Operation(response) = backend
        .request(BackendCommand::Execute {
            session_id: session_id.clone(),
            request: Iec104Command::Interrogate.request(),
        })
        .await
        .unwrap()
    else {
        panic!("operation result");
    };
    let snapshot = Iec104Snapshot::from_value(&response.value).unwrap();
    assert_eq!(snapshot.points[0].value, DataValue::Signed(-123));
    assert_eq!(snapshot.points[0].common_address, 2);
    update_and_verify(&mut backend, &session_id, &station.id).await;
    let mut write = Iec104Command::Interrogate.request();
    write.operation = OperationKind::Write;
    assert!(backend
        .request(BackendCommand::Execute {
            session_id: session_id.clone(),
            request: write
        })
        .await
        .is_err());
    backend
        .request(BackendCommand::StopSimulator {
            simulator_id: station.id,
        })
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            let BackendResult::Operation(reply) = backend
                .request(BackendCommand::Execute {
                    session_id: session_id.clone(),
                    request: Iec104Command::Snapshot.request(),
                })
                .await
                .unwrap()
            else {
                panic!("snapshot result");
            };
            if !Iec104Snapshot::from_value(&reply.value)
                .unwrap()
                .connected()
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    backend
        .request(BackendCommand::Disconnect { session_id })
        .await
        .unwrap();
    let _rebound = tokio::net::TcpListener::bind(station.endpoint.authority())
        .await
        .unwrap();
    backend.shutdown().await.unwrap();
}

async fn update_and_verify(
    backend: &mut ChildBackendClient,
    session_id: &rustman_iot_api::SessionId,
    simulator_id: &str,
) {
    use rustman_iot_api::simulation::{SimulationAction, SimulationControl, SimulationUpdateOutcome};
    let BackendResult::SimulationSnapshot(snapshot) = backend.request(BackendCommand::GetSimulationSnapshot {
        simulator_id: simulator_id.into(),
    }).await.unwrap() else { panic!("simulation snapshot") };
    let BackendResult::SimulationControlled(result) = backend.request(BackendCommand::ControlSimulation {
        simulator_id: simulator_id.into(),
        control: SimulationControl {
            instance_id: snapshot.instance_id, revision: snapshot.revision,
            point_ids: vec!["point".into()], action: SimulationAction::SetValue { value: DataValue::Signed(55) },
        },
    }).await.unwrap() else { panic!("simulation update") };
    assert_eq!(result.failures.len(), 0);
    assert_eq!(result.snapshot.points[0].update_outcome, Some(SimulationUpdateOutcome::Applied));
    assert!(result.snapshot.points[0].observed.is_none());
    let BackendResult::Operation(response) = backend
        .request(BackendCommand::Execute {
            session_id: session_id.clone(),
            request: Iec104Command::Interrogate.request(),
        })
        .await
        .unwrap()
    else {
        panic!("updated telemetry");
    };
    let updated = Iec104Snapshot::from_value(&response.value).unwrap();
    assert_eq!(updated.points[0].value, DataValue::Signed(55));
    assert_eq!(updated.points[0].quality, "0x80");
}
