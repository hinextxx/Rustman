use rustman_iot_api::*;
use rustman_iot_application::*;
use rustman_iot_runtime::{ProtocolConnector, ProtocolSession};
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

fn point(id: &str, target: &str, kind: &str) -> Point {
    Point {
        id: id.into(),
        target: target.into(),
        data_type: kind.into(),
        ..Default::default()
    }
}
fn list(protocol: ProtocolId, points: Vec<Point>) -> PointList {
    PointList {
        id: "test".into(),
        name: "Loopback".into(),
        protocol,
        interval_ms: 100,
        points,
    }
}
async fn read_all(session: &mut dyn ProtocolSession, list: PointList) -> PointPoller {
    let mut poller = PointPoller::new(list, false, Instant::now()).unwrap();
    while !poller.finished {
        let batch = poller.next(Instant::now()).unwrap();
        let result = match &batch.request {
            Ok(request) => session
                .execute(request.clone())
                .await
                .map(|r| r.value)
                .map_err(|e| e.to_string()),
            Err(e) => Err(e.clone()),
        };
        poller.complete(batch, &result, false, Instant::now());
    }
    poller
}

fn modbus_config() -> rustman_protocol_modbus::ModbusSimulatorConfig {
    rustman_protocol_modbus::ModbusSimulatorConfig {
        memory_size: 16,
        devices: [1_u64, 2]
            .into_iter()
            .map(|unit| {
                let mut device =
                    SimulatorDevice::new(format!("unit-{unit}"), format!("Unit {unit}"));
                device
                    .options
                    .insert("unit_id".into(), DataValue::Unsigned(unit));
                device
            })
            .collect(),
        points: [1_u64, 2]
            .into_iter()
            .map(|unit| {
                SimulatorDataPoint::new(
                    format!("p-{unit}"),
                    format!("unit-{unit}"),
                    "Value",
                    "holding:0",
                    "uint16",
                    DataValue::Unsigned(unit * 10),
                    SimulatorPointAccess::ReadWrite,
                )
            })
            .collect(),
        ..Default::default()
    }
}

async fn modbus_points(session: &mut dyn ProtocolSession, protocol: ProtocolId) {
    let first = point("first", "holding:0", "uint16");
    let second = Point {
        unit: 2,
        ..point("second", "holding:0", "uint16")
    };
    let poller = read_all(session, list(protocol.clone(), vec![first.clone(), second])).await;
    assert_eq!(
        poller.samples["first"].raw,
        Some(DataValue::List(vec![DataValue::Unsigned(10)]))
    );
    assert_eq!(
        poller.samples["second"].raw,
        Some(DataValue::List(vec![DataValue::Unsigned(20)]))
    );
    // Ordinary reads restore the connection's default unit instead of inheriting a point unit.
    let mut request = first.read_request(&protocol).unwrap();
    request.options.clear();
    assert_eq!(
        session.execute(request).await.unwrap().value,
        DataValue::List(vec![DataValue::Unsigned(10)])
    );
    let write = preview_point_write(&first, &protocol, "42", true).unwrap();
    let acknowledged = session.execute(write.write).await.unwrap().value;
    let received = session
        .execute(write.read_back.unwrap())
        .await
        .unwrap()
        .value;
    assert!(read_back_matches(&acknowledged, &received));
}

#[tokio::test]
async fn point_lists_modbus_tcp_units_partial_failure_and_read_back() {
    use rustman_protocol_modbus::*;
    let server = ModbusSimulator::start(modbus_config()).await.unwrap();
    let mut session = ModbusClient::connect(server.address(), 1, Duration::from_secs(1))
        .await
        .unwrap();
    modbus_points(&mut session, ProtocolId::ModbusTcp).await;
    // The combined read straddles the simulator limit; fallback preserves the valid row.
    let result = read_all(
        &mut session,
        list(
            ProtocolId::ModbusTcp,
            vec![
                point("valid", "holding:15", "uint16"),
                point("invalid", "holding:16", "uint16"),
            ],
        ),
    )
    .await;
    assert!(result.samples["valid"].error.is_none());
    assert!(result.samples["invalid"].error.is_some());
    session.disconnect().await.unwrap();
    server.shutdown().await.unwrap();
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "Requires owned socat PTYs; run with --ignored"]
async fn point_lists_modbus_rtu_socat_units_and_read_back() {
    use rustman_protocol_modbus::*;
    let pair = rustman_serial::test_support::SocatPair::spawn();
    let settings = |second| {
        SerialSettings::from_options(&BTreeMap::from([
            ("device".into(), pair.config(second).device),
            ("parity".into(), "None".into()),
            ("virtual_port".into(), "true".into()),
        ]))
        .unwrap()
    };
    let server = ModbusRtuSimulator::start(settings(true), modbus_config())
        .await
        .unwrap();
    let mut endpoint = Endpoint::new("", 0);
    endpoint.options = settings(false).options();
    let mut session = ModbusRtuConnector
        .connect(ConnectionOptions::new(endpoint, Duration::from_secs(2)))
        .await
        .unwrap();
    modbus_points(session.as_mut(), ProtocolId::ModbusRtu).await;
    session.disconnect().await.unwrap();
    server.shutdown().await.unwrap();
    drop(rustman_serial::open(&pair.config(false)).unwrap());
    drop(rustman_serial::open(&pair.config(true)).unwrap());
}

async fn plc_points(
    connector: &dyn ProtocolConnector,
    address: std::net::SocketAddr,
    mut options: BTreeMap<String, String>,
    points: Vec<Point>,
) {
    let protocol = connector.protocol();
    let mut endpoint = Endpoint::new(address.ip().to_string(), address.port());
    endpoint.options.append(&mut options);
    let mut session = connector
        .connect(ConnectionOptions::new(endpoint, Duration::from_secs(3)))
        .await
        .unwrap();
    let first = points[0].clone();
    let poller = read_all(session.as_mut(), list(protocol.clone(), points)).await;
    assert_eq!(poller.samples.len(), 2);
    for sample in poller.samples.values() {
        assert!(sample.error.is_none(), "{:?}", sample.error);
    }
    let preview = preview_point_write(&first, &protocol, "73", true).unwrap();
    let ack = session.execute(preview.write).await.unwrap().value;
    let read = session
        .execute(preview.read_back.unwrap())
        .await
        .unwrap()
        .value;
    assert!(read_back_matches(&ack, &read));
    session.disconnect().await.unwrap();
}

#[tokio::test]
async fn point_lists_plc_sequential_local_simulators() {
    use rustman_protocol_ethernet_ip::*;
    use rustman_protocol_fins::*;
    use rustman_protocol_mc::*;
    use rustman_protocol_s7::*;
    let s7 = SiemensS7Simulator::start(SiemensS7SimulatorConfig::default())
        .await
        .unwrap();
    plc_points(
        &SiemensS7Connector,
        s7.address(),
        BTreeMap::from([("slot".into(), "2".into())]),
        vec![
            point("word", "DB1.DBW2", "uint16"),
            point("real", "DB1.DBD4", "float32"),
        ],
    )
    .await;
    s7.shutdown().await.unwrap();
    let eip = EthernetIpSimulator::start(EthernetIpSimulatorConfig::default())
        .await
        .unwrap();
    plc_points(
        &EthernetIpConnector,
        eip.address(),
        BTreeMap::new(),
        vec![
            point("counter", "Counter", "dint"),
            point("again", "Counter", "dint"),
        ],
    )
    .await;
    eip.shutdown().await.unwrap();
    let fins = OmronFinsSimulator::start(OmronFinsSimulatorConfig::default())
        .await
        .unwrap();
    plc_points(
        &OmronFinsConnector,
        fins.address(),
        BTreeMap::new(),
        vec![
            point("word", "D100", "uint16"),
            Point {
                word_order: "little".into(),
                ..point("real", "D104", "float32")
            },
        ],
    )
    .await;
    fins.shutdown().await.unwrap();
    let mc = MitsubishiMcSimulator::start(MitsubishiMcSimulatorConfig::default())
        .await
        .unwrap();
    plc_points(
        &MitsubishiMcConnector,
        mc.address(),
        BTreeMap::new(),
        vec![
            point("word", "D100", "uint16"),
            point("real", "D104", "float32"),
        ],
    )
    .await;
    mc.shutdown().await.unwrap();
}
