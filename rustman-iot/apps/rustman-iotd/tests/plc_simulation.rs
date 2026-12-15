use rustman_iot_api::{simulation::*, BackendCommand, BackendResult, ConnectionOptions, DataValue,
    OperationKind, OperationRequest, ProtocolId, SessionId, SimulatorDataPoint, SimulatorPointAccess, SimulatorProfile};
use rustman_iot_application::definitions::parse_value;
use rustman_iot_client::ChildBackendClient;
use std::{collections::BTreeMap, time::Duration};

async fn snapshot(client: &mut ChildBackendClient, id: &str) -> SimulationSnapshot {
    let BackendResult::SimulationSnapshot(s) = client.request(BackendCommand::GetSimulationSnapshot { simulator_id: id.into() }).await.unwrap()
        else { panic!("expected snapshot") };
    s
}

async fn control(client: &mut ChildBackendClient, id: &str, ids: &[String], action: SimulationAction) -> SimulationControlResult {
    let s = snapshot(client, id).await;
    let BackendResult::SimulationControlled(result) = client.request(BackendCommand::ControlSimulation { simulator_id: id.into(),
        control: SimulationControl { instance_id: s.instance_id, revision: s.revision, point_ids: ids.to_vec(), action } }).await.unwrap()
        else { panic!("expected control acknowledgment") };
    assert!(result.failures.is_empty(), "{:?}", result.failures);
    result
}

fn operation(session: &SessionId, p: &SimulatorDataPoint, value: Option<DataValue>) -> BackendCommand {
    BackendCommand::Execute { session_id: session.clone(), request: OperationRequest {
        operation: if value.is_some() { OperationKind::Write } else { OperationKind::Read },
        target: p.target.clone(), quantity: Some(1), value,
        options: BTreeMap::from([("data_type".into(), DataValue::Text(p.data_type.clone())),
            ("word_order".into(), DataValue::Text("CDAB".into()))]),
    } }
}

async fn read(client: &mut ChildBackendClient, session: &SessionId, p: &SimulatorDataPoint) -> DataValue {
    let BackendResult::Operation(result) = client.request(operation(session, p, None)).await.unwrap()
        else { panic!("expected wire readback") };
    assert_ne!(result.diagnostics.len(), 0);
    result.value
}

#[allow(clippy::too_many_lines)] // One real worker and network lifecycle for all qualified scalar encodings.
async fn exercise(protocol: ProtocolId) {
    let mut client = ChildBackendClient::spawn(env!("CARGO_BIN_EXE_rustman-iotd")).unwrap();
    let mut profile = SimulatorProfile::new(protocol.clone(), "127.0.0.1:0");
    let cases = [("uint16", "4", "5"), ("int16", "-4", "-3"), ("uint32", "65536", "65537"),
        ("int32", "-65536", "-65535"), ("uint64", "9007199254740993", "9007199254740994"),
        ("int64", "-9007199254740993", "-9007199254740992"),
        ("float32", "21.5", "22.25"), ("float64", "21.5", "22.25"), ("bool", "false", "true")];
    for (index, (kind, seed, _)) in cases.iter().enumerate() {
        let address = if *kind == "bool" {
            if protocol == ProtocolId::OmronFins { "CIO0.1".into() } else { "M0".into() }
        } else { format!("D{}", 100 + index * 8) };
        let mut p = SimulatorDataPoint::new(index.to_string(), "", *kind, address, *kind,
            parse_value(kind, seed).unwrap(), SimulatorPointAccess::ReadOnly);
        p.options.insert("word_order".into(), DataValue::Text("CDAB".into()));
        p.simulation = SimulationRule::Sequence { interval_ms: 100, values: vec![cases[index].2.into()], repeat: false };
        profile.points.push(p);
    }
    let mut sentinel = SimulatorDataPoint::new("sentinel", "", "Unselected", "D200", "uint16", DataValue::Unsigned(77), SimulatorPointAccess::ReadWrite);
    sentinel.options.insert("word_order".into(), DataValue::Text("CDAB".into()));
    profile.points.push(sentinel.clone());
    let BackendResult::SimulatorStarted(service) = client.request(BackendCommand::StartConfiguredSimulator { profile: profile.clone() }).await.unwrap()
        else { panic!("expected service") };
    let initial = snapshot(&mut client, &service.id).await;
    assert_eq!(Some(initial.capabilities), SimulationCapabilities::for_id(&protocol));
    let BackendResult::Connected { session_id } = client.request(BackendCommand::Connect {
        protocol, options: ConnectionOptions::new(service.endpoint.clone(), Duration::from_secs(2)),
    }).await.unwrap() else { panic!("expected client") };
    for p in &profile.points { assert_eq!(read(&mut client, &session_id, p).await, p.value); }
    let ids = profile.points[..cases.len()].iter().map(|p| p.id.clone()).collect::<Vec<_>>();
    control(&mut client, &service.id, &ids, SimulationAction::Start).await;
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let s = snapshot(&mut client, &service.id).await;
            if s.points.iter().filter(|p| ids.contains(&p.point_id)).all(|p| p.phase == SimulationPhase::Completed) { break; }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }).await.unwrap();
    for (p, (kind, _, expected)) in profile.points.iter().zip(cases) {
        assert_eq!(read(&mut client, &session_id, p).await, parse_value(kind, expected).unwrap());
        assert!(client.request(operation(&session_id, p, Some(p.value.clone()))).await.is_err(), "Remote writes must respect read-only points");
    }
    assert_eq!(read(&mut client, &session_id, &sentinel).await, sentinel.value);
    control(&mut client, &service.id, &ids, SimulationAction::Reset).await;
    for p in &profile.points { assert_eq!(read(&mut client, &session_id, p).await, p.value); }
    client.request(BackendCommand::Disconnect { session_id }).await.unwrap();
    client.request(BackendCommand::StopSimulator { simulator_id: service.id }).await.unwrap();
    let BackendResult::SimulatorStarted(restarted) = client.request(BackendCommand::StartConfiguredSimulator { profile }).await.unwrap()
        else { panic!("expected restart") };
    let fresh = snapshot(&mut client, &restarted.id).await;
    assert_ne!(fresh.instance_id, initial.instance_id);
    assert!(fresh.points.iter().all(|p| p.phase == SimulationPhase::Ready));
    client.shutdown().await.unwrap();
}

#[tokio::test]
async fn fins_simulation_typed_wire_readback_and_remote_read_only() { exercise(ProtocolId::OmronFins).await; }

#[tokio::test]
async fn mc_simulation_typed_wire_readback_and_remote_read_only() { exercise(ProtocolId::MitsubishiMc).await; }

#[tokio::test]
async fn plc_simulation_rejects_overlapping_definitions_and_bit_word_aliases() {
    let mut client = ChildBackendClient::spawn(env!("CARGO_BIN_EXE_rustman-iotd")).unwrap();
    for (protocol, second, kind, value) in [
        (ProtocolId::OmronFins, "dm:100:uint16", "uint16", DataValue::Unsigned(1)),
        (ProtocolId::OmronFins, "D100.1", "bool", DataValue::Boolean(true)),
        (ProtocolId::MitsubishiMc, "D101", "uint16", DataValue::Unsigned(1)),
    ] {
        let mut profile = SimulatorProfile::new(protocol, "127.0.0.1:0");
        profile.points = vec![
            SimulatorDataPoint::new("a", "", "Wide", "D100", "uint32", DataValue::Unsigned(1), SimulatorPointAccess::ReadWrite),
            SimulatorDataPoint::new("b", "", "Alias", second, kind, value, SimulatorPointAccess::ReadWrite),
        ];
        assert!(client.request(BackendCommand::StartConfiguredSimulator { profile }).await.is_err());
    }
    client.shutdown().await.unwrap();
}

#[tokio::test]
async fn plc_static_alias_and_array_profiles_keep_basic_wire_support() {
    let mut client = ChildBackendClient::spawn(env!("CARGO_BIN_EXE_rustman-iotd")).unwrap();
    for protocol in [ProtocolId::OmronFins, ProtocolId::MitsubishiMc] {
        for (kind, value, quantity) in [("word", DataValue::Unsigned(17), 1),
            ("uint16", DataValue::List(vec![DataValue::Unsigned(17), DataValue::Unsigned(18)]), 2)] {
            let p = SimulatorDataPoint::new("p", "", "Static", "D100", kind, value.clone(), SimulatorPointAccess::ReadWrite);
            let mut profile = SimulatorProfile::new(protocol.clone(), "127.0.0.1:0");
            profile.points.push(p.clone());
            let BackendResult::SimulatorStarted(service) = client.request(BackendCommand::StartConfiguredSimulator { profile }).await.unwrap()
                else { panic!("expected existing static service") };
            let BackendResult::Connected { session_id } = client.request(BackendCommand::Connect { protocol: protocol.clone(),
                options: ConnectionOptions::new(service.endpoint, Duration::from_secs(2)) }).await.unwrap()
                else { panic!("expected client") };
            let mut command = operation(&session_id, &p, None);
            if let BackendCommand::Execute { request, .. } = &mut command { request.quantity = Some(quantity); }
            let BackendResult::Operation(response) = client.request(command).await.unwrap() else { panic!("expected readback") };
            assert_eq!(response.value, value);
            assert!(matches!(client.request(BackendCommand::GetSimulationSnapshot { simulator_id: service.id.clone() }).await.unwrap(), BackendResult::SimulationStaticOnly { .. }));
            client.request(BackendCommand::Disconnect { session_id }).await.unwrap();
            client.request(BackendCommand::StopSimulator { simulator_id: service.id }).await.unwrap();
        }
    }
    client.shutdown().await.unwrap();
}
