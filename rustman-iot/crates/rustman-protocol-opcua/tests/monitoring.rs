use rustman_iot_api::{
    ConnectionOptions, DataValue, Endpoint, OpcUaMonitorGroup, OperationKind, OperationRequest,
    SimulatorDataPoint, SimulatorPointAccess,
    simulation::{SimulationAction, SimulationControl, SimulationRule},
};
use rustman_iot_runtime::{ProtocolConnector, ProtocolSession};
use rustman_iot_simulator::simulation::SimulationRuntime;
use rustman_protocol_opcua::{OpcUaConnector, OpcUaSimulator, OpcUaSimulatorConfig};
use std::{collections::BTreeMap, time::Duration};

fn object(value: DataValue) -> BTreeMap<String, DataValue> {
    if let DataValue::Object(value) = value {
        value
    } else {
        panic!("expected object")
    }
}
fn items(value: DataValue) -> Vec<BTreeMap<String, DataValue>> {
    if let DataValue::List(rows) = value {
        rows.into_iter().map(object).collect()
    } else {
        panic!("expected rows")
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn monitor_groups_keep_partial_success_and_update_independently() {
    let server = OpcUaSimulator::start(OpcUaSimulatorConfig::default())
        .await
        .unwrap();
    let endpoint = Endpoint::new(server.address().ip().to_string(), server.address().port());
    let mut client = OpcUaConnector
        .connect(ConnectionOptions::new(endpoint, Duration::from_secs(10)))
        .await
        .unwrap();
    let node = format!("ns={};s=counter", server.namespace_index());
    let other = format!("ns={};s=temperature", server.namespace_index());
    let mut first = OpcUaMonitorGroup {
        nodes: vec![node.clone(), "ns=2;s=missing".into()],
        ..Default::default()
    };
    let result = object(
        client
            .execute(first.request(OperationKind::Subscribe))
            .await
            .unwrap()
            .value,
    );
    let rows = items(result["items"].clone());
    assert_eq!(rows.len(), 2);
    assert!(rows
        .iter()
        .any(|r| r["creation_status"] == DataValue::Text("Good".into())));
    let mut initial = first.request(OperationKind::Read);
    initial
        .options
        .insert("subscription".into(), DataValue::Boolean(true));
    wait_rows(client.as_mut(), initial, 2, |rows| {
        rows.iter().any(|r| r["good"] == DataValue::Boolean(false))
    })
    .await;
    let id = result["subscription_id"].clone();
    let second = OpcUaMonitorGroup {
        name: "Slow".into(),
        nodes: vec![other.clone()],
        publishing_ms: 1000,
        sampling_ms: 500,
        queue_size: 4,
        ..Default::default()
    };
    let second_result = object(
        client
            .execute(second.request(OperationKind::Subscribe))
            .await
            .unwrap()
            .value,
    );
    assert_ne!(id, second_result["subscription_id"]);
    first.nodes = vec![node.clone(), other];
    let changed = object(
        client
            .execute(first.request(OperationKind::Subscribe))
            .await
            .unwrap()
            .value,
    );
    assert_eq!(id, changed["subscription_id"]);
    assert_eq!(items(changed["items"].clone()).len(), 2);
    client
        .execute(OperationRequest {
            operation: OperationKind::Write,
            target: node.clone(),
            quantity: None,
            value: Some(DataValue::Unsigned(73)),
            options: BTreeMap::from([("data_type".into(), DataValue::Text("uint64".into()))]),
        })
        .await
        .unwrap();
    let mut latest = first.request(OperationKind::Read);
    latest
        .options
        .insert("subscription".into(), DataValue::Boolean(true));
    latest
        .options
        .insert("all_groups".into(), DataValue::Boolean(true));
    wait_rows(client.as_mut(), latest.clone(), 3, |rows| {
        rows.iter()
            .any(|r| r.get("value") == Some(&DataValue::Unsigned(73)))
    })
    .await;
    client
        .execute(first.request(OperationKind::Unsubscribe))
        .await
        .unwrap();
    assert_eq!(
        items(client.execute(latest.clone()).await.unwrap().value).len(),
        1
    );
    client
        .execute(second.request(OperationKind::Unsubscribe))
        .await
        .unwrap();
    assert!(client.execute(latest).await.is_err());
    client.disconnect().await.unwrap();
    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn monitor_four_groups_cover_256_nodes_and_reject_fifth() {
    let points = (0..300)
        .map(|i| {
            SimulatorDataPoint::new(
                format!("p{i}"),
                "device",
                format!("Point {i}"),
                format!("p{i}"),
                "uint32",
                DataValue::Unsigned(i),
                SimulatorPointAccess::ReadWrite,
            )
        })
        .collect();
    let server = OpcUaSimulator::start(OpcUaSimulatorConfig {
        points,
        ..Default::default()
    })
    .await
    .unwrap();
    let endpoint = Endpoint::new(server.address().ip().to_string(), server.address().port());
    let mut client = OpcUaConnector
        .connect(ConnectionOptions::new(endpoint, Duration::from_secs(20)))
        .await
        .unwrap();
    verify_browse_pagination(client.as_mut(), server.namespace_index()).await;
    let mut groups = Vec::new();
    for group in 0..4 {
        let config = OpcUaMonitorGroup {
            name: format!("Group {group}"),
            nodes: (group * 64..(group + 1) * 64)
                .map(|i| format!("ns={};s=p{i}", server.namespace_index()))
                .collect(),
            ..Default::default()
        };
        let result = object(
            client
                .execute(config.request(OperationKind::Subscribe))
                .await
                .unwrap()
                .value,
        );
        assert!(items(result["items"].clone())
            .iter()
            .all(|r| r["good"] == DataValue::Boolean(true)));
        groups.push(config);
    }
    let mut latest = groups[0].request(OperationKind::Read);
    latest
        .options
        .insert("subscription".into(), DataValue::Boolean(true));
    latest
        .options
        .insert("all_groups".into(), DataValue::Boolean(true));
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let rows = items(client.execute(latest.clone()).await.unwrap().value);
            assert_eq!(rows.len(), 256);
            if rows.iter().all(|r| r.contains_key("received_unix_ms")) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .unwrap();
    let mut fifth = groups[0].clone();
    fifth.name = "Overflow".into();
    assert!(client
        .execute(fifth.request(OperationKind::Subscribe))
        .await
        .is_err());
    for group in groups {
        client
            .execute(group.request(OperationKind::Unsubscribe))
            .await
            .unwrap();
    }
    client.disconnect().await.unwrap();
    server.shutdown().await.unwrap();
}

async fn wait_rows(
    client: &mut dyn ProtocolSession,
    request: OperationRequest,
    count: usize,
    predicate: impl Fn(&[BTreeMap<String, DataValue>]) -> bool,
) {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let rows = items(client.execute(request.clone()).await.unwrap().value);
            assert_eq!(rows.len(), count);
            if predicate(&rows) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .unwrap();
}

async fn verify_browse_pagination(client: &mut dyn ProtocolSession, namespace: u16) {
    let mut request = OperationRequest {
        operation: OperationKind::Discover,
        target: format!("ns={namespace};s=rustman"),
        quantity: None,
        value: None,
        options: BTreeMap::new(),
    };
    let first = object(client.execute(request.clone()).await.unwrap().value);
    assert_eq!(items(first["references"].clone()).len(), 256);
    assert_eq!(first["truncated"], DataValue::Boolean(true));
    request
        .options
        .insert("continue".into(), DataValue::Boolean(true));
    let second = object(client.execute(request.clone()).await.unwrap().value);
    let refs = items(first["references"].clone())
        .into_iter()
        .chain(items(second["references"].clone()));
    let prefix = format!("ns={namespace};s=p");
    let point_ids: std::collections::BTreeSet<_> = refs
        .filter_map(|row| match row.get("node_id") {
            Some(DataValue::Text(id)) if id.starts_with(&prefix) => Some(id.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(point_ids.len(), 300);
    assert_eq!(second["truncated"], DataValue::Boolean(false));
    assert!(client.execute(request).await.is_err());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn monitor_simulator_publishes_configured_bad_quality_and_timestamps() {
    let mut point = SimulatorDataPoint::new(
        "counter",
        "server",
        "Counter",
        "counter",
        "uint64",
        DataValue::Unsigned(0),
        SimulatorPointAccess::ReadWrite,
    );
    point.simulation = SimulationRule::Sequence {
        interval_ms: 100,
        values: vec!["1".into(), "2".into()],
        repeat: true,
    };
    point.options.insert("bad_every".into(), DataValue::Unsigned(1));
    let server = OpcUaSimulator::start(OpcUaSimulatorConfig {
        points: vec![point],
        ..Default::default()
    })
    .await
    .unwrap();
    let runtime = SimulationRuntime::spawn(server.points().to_vec(), server.simulation_target()).unwrap();
    let snapshot = runtime.snapshot();
    runtime.control(SimulationControl {
        instance_id: snapshot.instance_id,
        revision: snapshot.revision,
        point_ids: vec!["counter".into()],
        action: SimulationAction::Start,
    }).await.unwrap();
    let endpoint = Endpoint::new(server.address().ip().to_string(), server.address().port());
    let mut client = OpcUaConnector
        .connect(ConnectionOptions::new(endpoint, Duration::from_secs(5)))
        .await
        .unwrap();
    let config = OpcUaMonitorGroup {
        nodes: vec![format!("ns={};s=counter", server.namespace_index())],
        publishing_ms: 100,
        sampling_ms: 100,
        ..Default::default()
    };
    client
        .execute(config.request(OperationKind::Subscribe))
        .await
        .unwrap();
    let mut latest = config.request(OperationKind::Read);
    latest
        .options
        .insert("subscription".into(), DataValue::Boolean(true));
    wait_rows(client.as_mut(), latest, 1, |rows| {
        rows[0].get("status") == Some(&DataValue::Text("BadNoCommunication".into()))
            && rows[0].contains_key("source_timestamp")
            && rows[0].contains_key("received_unix_ms")
    })
    .await;
    client.disconnect().await.unwrap();
    runtime.shutdown().await.unwrap();
    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn monitor_absolute_deadband_suppresses_small_changes_and_reports_invalid_types() {
    let server = OpcUaSimulator::start(OpcUaSimulatorConfig::default())
        .await
        .unwrap();
    let mut client = OpcUaConnector
        .connect(ConnectionOptions::new(
            Endpoint::new(server.address().ip().to_string(), server.address().port()),
            Duration::from_secs(5),
        ))
        .await
        .unwrap();
    let target = format!("ns={};s=counter", server.namespace_index());
    let config = OpcUaMonitorGroup {
        nodes: vec![
            target.clone(),
            format!("ns={};s=message", server.namespace_index()),
        ],
        absolute_deadband: "10".into(),
        publishing_ms: 100,
        sampling_ms: 100,
        ..Default::default()
    };
    client
        .execute(config.request(OperationKind::Subscribe))
        .await
        .unwrap();
    let mut latest = config.request(OperationKind::Read);
    latest
        .options
        .insert("subscription".into(), DataValue::Boolean(true));
    wait_rows(client.as_mut(), latest.clone(), 2, |rows| {
        rows.iter()
            .any(|r| r.get("value") == Some(&DataValue::Unsigned(0)))
            && rows
                .iter()
                .any(|r| r.get("good") == Some(&DataValue::Boolean(false)))
    })
    .await;
    for value in [3, 30] {
        client
            .execute(OperationRequest {
                operation: OperationKind::Write,
                target: target.clone(),
                quantity: None,
                value: Some(DataValue::Unsigned(value)),
                options: BTreeMap::from([("data_type".into(), DataValue::Text("uint64".into()))]),
            })
            .await
            .unwrap();
        if value == 3 {
            tokio::time::sleep(Duration::from_millis(600)).await;
            let rows = items(client.execute(latest.clone()).await.unwrap().value);
            assert!(rows
                .iter()
                .any(|r| r.get("value") == Some(&DataValue::Unsigned(0))));
        } else {
            wait_rows(client.as_mut(), latest.clone(), 2, |rows| {
                rows.iter()
                    .any(|r| r.get("value") == Some(&DataValue::Unsigned(30)))
            })
            .await;
        }
    }
    client.disconnect().await.unwrap();
    server.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn monitor_closed_transport_does_not_report_cached_values_as_live() {
    let server = OpcUaSimulator::start(OpcUaSimulatorConfig::default())
        .await
        .unwrap();
    let mut client = OpcUaConnector
        .connect(ConnectionOptions::new(
            Endpoint::new(server.address().ip().to_string(), server.address().port()),
            Duration::from_secs(3),
        ))
        .await
        .unwrap();
    let config = OpcUaMonitorGroup {
        nodes: vec![format!("ns={};s=counter", server.namespace_index())],
        ..Default::default()
    };
    client
        .execute(config.request(OperationKind::Subscribe))
        .await
        .unwrap();
    let mut latest = config.request(OperationKind::Read);
    latest
        .options
        .insert("subscription".into(), DataValue::Boolean(true));
    wait_rows(client.as_mut(), latest.clone(), 1, |rows| {
        rows[0].contains_key("received_unix_ms")
    })
    .await;
    server.shutdown().await.unwrap();
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let Err(error) = client.execute(latest.clone()).await {
                assert!(matches!(
                    error,
                    rustman_iot_runtime::RuntimeError::Connection(_)
                        | rustman_iot_runtime::RuntimeError::TransientConnection(_)
                ));
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .unwrap();
}
