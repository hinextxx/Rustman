use rustman_iot_api::{simulation::*, BackendCommand, BackendResult, DataValue, ProtocolId,
    SimulatorDataPoint, SimulatorPointAccess, SimulatorProfile};
use rustman_iot_application::definitions::{parse_value, patched, Patch, PointDefinition};
use rustman_iot_client::ChildBackendClient;
use std::{collections::HashSet, time::Duration};

async fn snapshot(client: &mut ChildBackendClient, id: &str) -> SimulationSnapshot {
    let BackendResult::SimulationSnapshot(snapshot) = client.request(
        BackendCommand::GetSimulationSnapshot { simulator_id: id.into() }
    ).await.unwrap() else { panic!("expected simulation snapshot") };
    snapshot
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // Follow authored definitions across the complete worker lifecycle.
async fn bulk_authored_rules_execute_and_reset_across_real_workers() {
    let mut client = ChildBackendClient::spawn(env!("CARGO_BIN_EXE_rustman-iotd")).unwrap();
    for (key, protocol, kind, targets) in [
        ("modbus", ProtocolId::ModbusTcp, "uint16", ["input:0", "input:1", "input:2"]),
        ("opcua", ProtocolId::OpcUa, "uint16", ["first", "second", "sentinel"]),
        ("iec104", ProtocolId::Iec104, "int16", ["1:100", "1:101", "1:102"]),
    ] {
        let source = targets.map(|target| PointDefinition {
            id: target.into(), name: target.into(), target: target.into(),
            device_id: "unit-1".into(), data_type: kind.into(), value: "4".into(),
            writable: false, ..Default::default()
        });
        let ids = HashSet::from([targets[0].to_string(), targets[1].to_string()]);
        let caps = SimulationCapabilities::for_protocol(key).unwrap();
        let patch = Patch { simulation: Some(SimulationRule::Sequence {
            interval_ms: caps.minimum_interval_ms, values: vec!["55".into()], repeat: false,
        }), ..Default::default() };
        let authored = patched(&source, &ids, &patch, key).unwrap();
        let mut profile = SimulatorProfile::new(protocol, "127.0.0.1:0");
        let mut device = rustman_iot_api::SimulatorDevice::new("unit-1", "Unit 1");
        device.options.insert("unit_id".into(), DataValue::Unsigned(1));
        profile.devices.push(device);
        profile.points = authored.iter().map(|row| {
            let mut point = SimulatorDataPoint::new(&row.id, &row.device_id, &row.name, &row.target,
                &row.data_type, parse_value(&row.data_type, &row.value).unwrap(), SimulatorPointAccess::ReadOnly);
            point.simulation = row.simulation.clone();
            point
        }).collect();
        let BackendResult::SimulatorStarted(service) = client.request(
            BackendCommand::StartConfiguredSimulator { profile: profile.clone() }
        ).await.unwrap() else { panic!("expected service") };
        let initial = snapshot(&mut client, &service.id).await;
        assert_eq!(initial.capabilities, caps);
        assert!(initial.points.iter().all(|p| p.phase == SimulationPhase::Ready));
        let control = |snapshot: &SimulationSnapshot, action| BackendCommand::ControlSimulation {
            simulator_id: service.id.clone(), control: SimulationControl {
                instance_id: snapshot.instance_id.clone(), revision: snapshot.revision,
                point_ids: targets[..2].iter().map(|id| (*id).into()).collect(), action,
            },
        };
        client.request(control(&initial, SimulationAction::Start)).await.unwrap();
        let completed = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let current = snapshot(&mut client, &service.id).await;
                if current.points.iter().filter(|p| ids.contains(&p.point_id)).all(|p| p.phase == SimulationPhase::Completed) { break current; }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        }).await.unwrap();
        let value = |n| if kind == "int16" { DataValue::Signed(n) } else { DataValue::Unsigned(n.cast_unsigned()) };
        for point in &completed.points {
            if ids.contains(&point.point_id) {
                assert_eq!(point.last_applied, Some(value(55)));
                assert_eq!(point.update_outcome, Some(SimulationUpdateOutcome::Applied));
            } else {
                assert_eq!(point.phase, SimulationPhase::Ready);
                assert!(point.last_applied.is_none());
            }
        }
        let BackendResult::SimulationControlled(reset) = client.request(control(&completed, SimulationAction::Reset)).await.unwrap() else { panic!("expected reset") };
        assert!(reset.snapshot.points.iter().filter(|p| ids.contains(&p.point_id)).all(|p| p.last_applied == Some(value(4))));
        assert!(authored.iter().all(|p| p.value == "4"));
        client.request(BackendCommand::StopSimulator { simulator_id: service.id.clone() }).await.unwrap();
        let BackendResult::SimulatorStarted(restarted) = client.request(BackendCommand::StartConfiguredSimulator { profile }).await.unwrap() else { panic!("expected restart") };
        let fresh = snapshot(&mut client, &restarted.id).await;
        assert_ne!(fresh.instance_id, initial.instance_id);
        assert!(fresh.points.iter().all(|p| p.phase == SimulationPhase::Ready));
        client.request(BackendCommand::StopSimulator { simulator_id: restarted.id }).await.unwrap();
    }
    client.shutdown().await.unwrap();
}
