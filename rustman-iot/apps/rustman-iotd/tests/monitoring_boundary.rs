use std::{collections::BTreeMap, time::Duration};

use rustman_iot_api::{
    BackendCommand, BackendResult, ConnectionOptions, DataValue, OpcUaMonitorGroup, OperationKind,
    ProtocolId, SimulatorDataPoint, SimulatorPointAccess, SimulatorProfile,
    simulation::SimulationRule,
};
use rustman_iot_client::ChildBackendClient;

#[tokio::test]
#[allow(clippy::too_many_lines)] // One monitored service lifecycle across the real worker boundary.
async fn monitoring_crosses_process_boundary_with_simulated_quality_changes() {
    let mut client = ChildBackendClient::spawn(env!("CARGO_BIN_EXE_rustman-iotd")).unwrap();
    let simulator = client
        .request(BackendCommand::StartConfiguredSimulator {
            profile: changing_profile(),
        })
        .await
        .unwrap();
    let BackendResult::SimulatorStarted(simulator) = simulator else {
        panic!("expected simulator");
    };
    let snapshot = client
        .request(BackendCommand::GetSimulationSnapshot {
            simulator_id: simulator.id.clone(),
        })
        .await
        .unwrap();
    let rustman_iot_api::BackendResult::SimulationSnapshot(snapshot) = snapshot else {
        panic!("expected simulation snapshot");
    };
    client
        .request(BackendCommand::ControlSimulation {
            simulator_id: simulator.id.clone(),
            control: rustman_iot_api::simulation::SimulationControl {
                instance_id: snapshot.instance_id,
                revision: snapshot.revision,
                point_ids: vec!["counter".into()],
                action: rustman_iot_api::simulation::SimulationAction::Start,
            },
        })
        .await
        .unwrap();
    let config = OpcUaMonitorGroup {
        nodes: vec![format!(
            "ns={};s=counter",
            simulator.endpoint.options["namespace_index"]
        )],
        publishing_ms: 100,
        sampling_ms: 100,
        ..Default::default()
    };
    let connected = client
        .request(BackendCommand::Connect {
            protocol: ProtocolId::OpcUa,
            options: ConnectionOptions::new(simulator.endpoint, Duration::from_secs(5)),
        })
        .await
        .unwrap();
    let BackendResult::Connected { session_id } = connected else {
        panic!("expected session");
    };
    client
        .request(BackendCommand::Execute {
            session_id: session_id.clone(),
            request: config.request(OperationKind::Subscribe),
        })
        .await
        .unwrap();
    let mut request = config.request(OperationKind::Read);
    request
        .options
        .insert("subscription".into(), DataValue::Boolean(true));
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let result = client
                .request(BackendCommand::Execute {
                    session_id: session_id.clone(),
                    request: request.clone(),
                })
                .await
                .unwrap();
            let BackendResult::Operation(result) = result else {
                panic!("expected operation");
            };
            let DataValue::List(rows) = result.value else {
                panic!("expected samples");
            };
            let DataValue::Object(row) = &rows[0] else {
                panic!("expected row");
            };
            if row.get("status") == Some(&DataValue::Text("BadNoCommunication".into())) {
                assert!(row.contains_key("received_unix_ms"));
                assert_eq!(row.get("group"), Some(&DataValue::Text("Default".into())));
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .unwrap();
    client
        .request(BackendCommand::Execute {
            session_id: session_id.clone(),
            request: config.request(OperationKind::Unsubscribe),
        })
        .await
        .unwrap();
    assert!(client
        .request(BackendCommand::Execute {
            session_id: session_id.clone(),
            request,
        })
        .await
        .is_err());
    client
        .request(BackendCommand::Disconnect { session_id })
        .await
        .unwrap();
    client
        .request(BackendCommand::StopSimulator {
            simulator_id: simulator.id,
        })
        .await
        .unwrap();
    client.shutdown().await.unwrap();
}

fn changing_profile() -> SimulatorProfile {
    let mut counter = SimulatorDataPoint::new(
        "counter",
        "server",
        "Counter",
        "counter",
        "uint64",
        DataValue::Unsigned(0),
        SimulatorPointAccess::ReadWrite,
    );
    counter.simulation = SimulationRule::Sequence {
        interval_ms: 100,
        values: vec!["1".into(), "2".into()],
        repeat: true,
    };
    counter.options.insert("bad_every".into(), DataValue::Unsigned(1));
    SimulatorProfile {
        protocol: ProtocolId::OpcUa,
        bind: "127.0.0.1:0".into(),
        options: BTreeMap::new(),
        devices: vec![rustman_iot_api::SimulatorDevice::new("server", "Server")],
        points: vec![counter],
    }
}
