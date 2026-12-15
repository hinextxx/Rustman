use rustman_iot_api::{
    simulation::*, BackendCommand, BackendResult, DataValue, ProtocolId, SimulatorDataPoint,
    SimulatorPointAccess, SimulatorProfile,
};
use rustman_iot_client::ChildBackendClient;
use std::collections::BTreeMap;

async fn snapshot(client: &mut ChildBackendClient, id: &str) -> SimulationSnapshot {
    let result = client
        .request(BackendCommand::GetSimulationSnapshot {
            simulator_id: id.into(),
        })
        .await
        .unwrap();
    let BackendResult::SimulationSnapshot(snapshot) = result else {
        panic!("Expected simulation snapshot")
    };
    snapshot
}

#[tokio::test]
async fn bacnet_worker_installs_only_qualified_polling_capabilities() {
    let mut client = ChildBackendClient::spawn(env!("CARGO_BIN_EXE_rustman-iotd")).unwrap();
    let mut profile = SimulatorProfile::new(ProtocolId::BacnetIp, "127.0.0.1:0");
    let mut point = SimulatorDataPoint::new("p", "", "Analog", "analog-value:1/present-value",
        "real", DataValue::Float(21.5), SimulatorPointAccess::ReadWrite);
    point.simulation = SimulationRule::Ramp { interval_ms: 100, decreasing: false, step: "0.25".into(),
        minimum: "0".into(), maximum: "30".into(), wrap: false };
    profile.points.push(point);
    let BackendResult::SimulatorStarted(service) = client.request(BackendCommand::StartConfiguredSimulator { profile }).await.unwrap()
        else { panic!("expected BACnet service") };
    let state = snapshot(&mut client, &service.id).await;
    assert_eq!(Some(state.capabilities.clone()), SimulationCapabilities::for_id(&ProtocolId::BacnetIp));
    assert!(!state.capabilities.native_notifications);
    assert_eq!(state.points[0].phase, SimulationPhase::Ready);
    client.shutdown().await.unwrap();
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // One service lifecycle across a real child-process boundary.
async fn simulation_process_controls_preserve_seed_and_fence_restarted_service() {
    let mut client = ChildBackendClient::spawn(env!("CARGO_BIN_EXE_rustman-iotd")).unwrap();
    let mut point = SimulatorDataPoint::new(
        "p",
        "",
        "Counter",
        "input:0",
        "uint16",
        DataValue::Unsigned(4),
        SimulatorPointAccess::ReadOnly,
    );
    point.simulation = SimulationRule::Ramp {
        interval_ms: 100,
        decreasing: false,
        step: "1".into(),
        minimum: "0".into(),
        maximum: "10".into(),
        wrap: false,
    };
    let profile = SimulatorProfile {
        protocol: ProtocolId::ModbusTcp,
        bind: "127.0.0.1:0".into(),
        options: BTreeMap::new(),
        devices: vec![],
        points: vec![point],
    };
    let started = client
        .request(BackendCommand::StartConfiguredSimulator {
            profile: profile.clone(),
        })
        .await
        .unwrap();
    let BackendResult::SimulatorStarted(service) = started else {
        panic!("Expected simulator")
    };
    let initial = snapshot(&mut client, &service.id).await;
    assert_eq!(initial.points[0].phase, SimulationPhase::Ready);
    let mut control = SimulationControl {
        instance_id: initial.instance_id,
        revision: initial.revision,
        point_ids: vec!["p".into()],
        action: SimulationAction::Start,
    };
    assert!(matches!(
        client
            .request(BackendCommand::ControlSimulation {
                simulator_id: service.id.clone(),
                control: control.clone()
            })
            .await
            .unwrap(),
        BackendResult::SimulationControlled(_)
    ));
    assert!(client
        .request(BackendCommand::ControlSimulation {
            simulator_id: service.id.clone(),
            control: control.clone()
        })
        .await
        .is_err());
    let current = snapshot(&mut client, &service.id).await;
    control.revision = current.revision;
    control.action = SimulationAction::Pause;
    client
        .request(BackendCommand::ControlSimulation {
            simulator_id: service.id.clone(),
            control: control.clone(),
        })
        .await
        .unwrap();
    let paused = snapshot(&mut client, &service.id).await;
    control.revision = paused.revision;
    control.action = SimulationAction::Reset;
    let reset = client
        .request(BackendCommand::ControlSimulation {
            simulator_id: service.id.clone(),
            control: control.clone(),
        })
        .await
        .unwrap();
    let BackendResult::SimulationControlled(reset) = reset else {
        panic!("Expected acknowledgment")
    };
    assert_eq!(
        reset.snapshot.points[0].last_applied,
        Some(DataValue::Unsigned(4))
    );
    client
        .request(BackendCommand::StopSimulator {
            simulator_id: service.id.clone(),
        })
        .await
        .unwrap();
    let mut profile = profile;
    profile.bind = service.endpoint.authority();
    let restarted = client
        .request(BackendCommand::StartConfiguredSimulator { profile })
        .await
        .unwrap();
    let BackendResult::SimulatorStarted(restarted) = restarted else {
        panic!("Expected simulator")
    };
    assert_eq!(restarted.id, service.id);
    assert!(client
        .request(BackendCommand::ControlSimulation {
            simulator_id: restarted.id.clone(),
            control
        })
        .await
        .is_err());
    let fresh = snapshot(&mut client, &restarted.id).await;
    assert_eq!(fresh.points[0].phase, SimulationPhase::Ready);
    assert_ne!(fresh.instance_id, reset.snapshot.instance_id);
    client.shutdown().await.unwrap();
}

#[tokio::test]
async fn simulation_process_rejects_unqualified_rules_without_starting_service() {
    let mut client = ChildBackendClient::spawn(env!("CARGO_BIN_EXE_rustman-iotd")).unwrap();
    let mut point = SimulatorDataPoint::new(
        "p",
        "",
        "Counter",
        "D0",
        "bool",
        DataValue::Boolean(false),
        SimulatorPointAccess::ReadWrite,
    );
    point.simulation = SimulationRule::Toggle { interval_ms: 100 };
    assert!(client
        .request(BackendCommand::StartConfiguredSimulator {
            profile: SimulatorProfile {
                protocol: ProtocolId::MitsubishiMc,
                bind: "127.0.0.1:0".into(),
                options: BTreeMap::new(),
                devices: vec![],
                points: vec![point]
            }
        })
        .await
        .is_err());
    assert_eq!(
        client
            .request(BackendCommand::ListSimulators)
            .await
            .unwrap(),
        BackendResult::Simulators(vec![])
    );
    client.shutdown().await.unwrap();
}

#[tokio::test]
async fn simulation_process_iec104_uses_native_notifications_without_local_readback() {
    let mut client = ChildBackendClient::spawn(env!("CARGO_BIN_EXE_rustman-iotd")).unwrap();
    let mut point = SimulatorDataPoint::new(
        "station-point",
        "",
        "Telemetry",
        "1:100",
        "bool",
        DataValue::Boolean(true),
        SimulatorPointAccess::ReadOnly,
    );
    point.simulation = SimulationRule::Sequence {
        interval_ms: 500,
        values: vec!["false".into()],
        repeat: false,
    };
    let started = client
        .request(BackendCommand::StartConfiguredSimulator {
            profile: SimulatorProfile {
                protocol: ProtocolId::Iec104,
                bind: "127.0.0.1:0".into(),
                options: BTreeMap::new(),
                devices: vec![],
                points: vec![point],
            },
        })
        .await
        .unwrap();
    let BackendResult::SimulatorStarted(service) = started else {
        panic!("Expected IEC104 simulator")
    };
    let initial = snapshot(&mut client, &service.id).await;
    assert!(!initial.capabilities.observed_values);
    assert!(initial.capabilities.native_notifications);
    let control = SimulationControl {
        instance_id: initial.instance_id,
        revision: initial.revision,
        point_ids: vec!["station-point".into()],
        action: SimulationAction::Start,
    };
    client
        .request(BackendCommand::ControlSimulation {
            simulator_id: service.id.clone(),
            control,
        })
        .await
        .unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(3), async {
        loop {
            let current = snapshot(&mut client, &service.id).await;
            let point = &current.points[0];
            if point.phase == SimulationPhase::Completed {
                assert_eq!(point.update_outcome, Some(SimulationUpdateOutcome::Applied));
                assert_eq!(point.last_applied, Some(DataValue::Boolean(false)));
                assert!(point.observed.is_none());
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    client
        .request(BackendCommand::StopSimulator {
            simulator_id: service.id,
        })
        .await
        .unwrap();
    client.shutdown().await.unwrap();
}

#[tokio::test]
async fn simulation_process_rejects_legacy_timers_and_excludes_disabled_devices() {
    let mut client = ChildBackendClient::spawn(env!("CARGO_BIN_EXE_rustman-iotd")).unwrap();
    for (protocol, target, kind, value) in [
        (ProtocolId::OpcUa, "counter", "uint16", DataValue::Unsigned(1)),
        (ProtocolId::Iec104, "1:100", "int16", DataValue::Signed(1)),
        (ProtocolId::Dlt645, "000000000011:00010000", "float64", DataValue::Float(2.75)),
    ] {
        let mut profile = SimulatorProfile::new(protocol, "127.0.0.1:0");
        let mut disabled = rustman_iot_api::SimulatorDevice::new("off", "Disabled");
        disabled.enabled = false;
        profile.devices.push(disabled);
        let point = SimulatorDataPoint::new("a", "", "Active", target, kind, value, SimulatorPointAccess::ReadOnly);
        let mut hidden = point.clone();
        hidden.id = "b".into();
        hidden.device_id = "off".into();
        hidden.target = "invalid-disabled-target".into();
        profile.points = vec![point, hidden];
        profile.options.insert("update_interval_ms".into(), DataValue::Unsigned(500));
        assert!(client.request(BackendCommand::StartConfiguredSimulator { profile: profile.clone() }).await.is_err());
        assert_eq!(client.request(BackendCommand::ListSimulators).await.unwrap(), BackendResult::Simulators(vec![]));
        profile.options.clear();
        let BackendResult::SimulatorStarted(service) = client.request(BackendCommand::StartConfiguredSimulator { profile }).await.unwrap() else { panic!("service") };
        let current = snapshot(&mut client, &service.id).await;
        assert_eq!(current.points.len(), 1);
        assert_eq!(current.points[0].point_id, "a");
        client.request(BackendCommand::StopSimulator { simulator_id: service.id }).await.unwrap();
    }
    client.shutdown().await.unwrap();
}
