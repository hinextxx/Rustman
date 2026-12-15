use rustman_iot_api::{
    iec104::{Iec104Command, Iec104Snapshot},
    ConnectionOptions, DataValue, Endpoint, OperationKind, ProtocolId, SimulatorDataPoint,
    SimulatorPointAccess, SimulatorProfile,
};
use rustman_iot_runtime::{ProtocolConnector, ProtocolSession};
use rustman_protocol_iec104::{Iec104Connector, Iec104Simulator};
use std::{sync::Arc, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    time::timeout,
};

const WAIT: Duration = Duration::from_secs(4);
const START_ACT: &[u8] = &[0x68, 4, 7, 0, 0, 0];
const START_CON: &[u8] = &[0x68, 4, 11, 0, 0, 0];
const TEST_ACT: &[u8] = &[0x68, 4, 67, 0, 0, 0];
const TEST_CON: &[u8] = &[0x68, 4, 131, 0, 0, 0];

fn options(address: std::net::SocketAddr) -> ConnectionOptions {
    ConnectionOptions::new(
        Endpoint::new(address.ip().to_string(), address.port()),
        Duration::from_millis(700),
    )
}

async fn frame(peer: &mut TcpStream) -> Vec<u8> {
    timeout(WAIT, async {
        let mut header = [0; 2];
        peer.read_exact(&mut header).await.unwrap();
        assert_eq!(header[0], 0x68);
        let mut bytes = vec![0; usize::from(header[1]) + 2];
        bytes[..2].copy_from_slice(&header);
        peer.read_exact(&mut bytes[2..]).await.unwrap();
        bytes
    })
    .await
    .unwrap()
}

async fn next_i(peer: &mut TcpStream) -> Vec<u8> {
    loop {
        let bytes = frame(peer).await;
        if bytes == TEST_ACT {
            peer.write_all(TEST_CON).await.unwrap();
        } else if bytes[2] & 1 == 0 {
            return bytes;
        }
    }
}

async fn pair() -> (Box<dyn ProtocolSession>, TcpStream, TcpListener) {
    pair_with_controls(false).await
}

async fn pair_with_controls(controls: bool) -> (Box<dyn ProtocolSession>, TcpStream, TcpListener) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut endpoint = options(listener.local_addr().unwrap());
    endpoint
        .endpoint
        .options
        .insert("allow_controls".into(), controls.to_string());
    let task = tokio::spawn(async move { Iec104Connector.connect(endpoint).await });
    let (mut peer, _) = listener.accept().await.unwrap();
    assert_eq!(frame(&mut peer).await, START_ACT);
    peer.write_all(START_CON).await.unwrap();
    (task.await.unwrap().unwrap(), peer, listener)
}

async fn snapshot(session: &mut dyn ProtocolSession) -> Iec104Snapshot {
    Iec104Snapshot::from_value(
        &session
            .execute(Iec104Command::Snapshot.request())
            .await
            .unwrap()
            .value,
    )
    .unwrap()
}

async fn closed(session: &mut dyn ProtocolSession) -> Iec104Snapshot {
    timeout(WAIT, async {
        loop {
            let s = snapshot(session).await;
            if !s.connected() {
                return s;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap()
}

#[tokio::test]
async fn basic_gi_checks_wire_bytes_values_quality_and_completion() {
    let (mut session, mut peer, _) = pair().await;
    let station = tokio::spawn(async move {
        let request = next_i(&mut peer).await;
        assert_eq!(&request[6..], &[100, 1, 6, 0, 1, 0, 0, 0, 0, 20]);
        let reply = [
            // Confirmation, invalid-quality ON point, and termination (N(R)=1).
            &[0x68, 14, 0, 0, 2, 0, 100, 1, 7, 0, 1, 0, 0, 0, 0, 20][..],
            &[0x68, 14, 2, 0, 2, 0, 1, 1, 20, 0, 1, 0, 100, 0, 0, 0x81][..],
            &[0x68, 14, 4, 0, 2, 0, 100, 1, 10, 0, 1, 0, 0, 0, 0, 20][..],
        ]
        .concat();
        for chunk in reply.chunks(5) {
            peer.write_all(chunk).await.unwrap();
        }
        peer
    });
    let response = session
        .execute(Iec104Command::Interrogate.request())
        .await
        .unwrap();
    let _peer = station.await.unwrap();
    let s = Iec104Snapshot::from_value(&response.value).unwrap();
    assert_eq!(s.message, "General interrogation completed");
    assert_eq!(s.points.len(), 1);
    assert_eq!(s.points[0].ioa, 100);
    assert_eq!(s.points[0].value, DataValue::Boolean(true));
    assert_eq!(s.points[0].quality, "0x80");
    session.disconnect().await.unwrap();
}

#[tokio::test]
async fn peer_eof_is_visible_without_automatic_reconnect() {
    let (mut session, peer, listener) = pair().await;
    drop(peer);
    assert!(closed(session.as_mut()).await.message.contains("failed"));
    assert!(timeout(Duration::from_millis(300), listener.accept())
        .await
        .is_err());
}

#[tokio::test]
async fn malformed_decoder_panic_is_detected_and_worker_is_released() {
    let (mut session, mut peer, listener) = pair().await;
    peer.write_all(&[0x68, 13, 0, 0, 0, 0, 102, 128, 3, 0, 1, 0, 0, 0, 0])
        .await
        .unwrap();
    assert!(closed(session.as_mut())
        .await
        .message
        .contains("receiver unavailable"));
    session.disconnect().await.unwrap();
    assert!(timeout(Duration::from_millis(300), listener.accept())
        .await
        .is_err());
}

#[tokio::test]
async fn negative_gi_never_reports_success() {
    let (mut session, mut peer, _) = pair().await;
    let station = tokio::spawn(async move {
        next_i(&mut peer).await;
        peer.write_all(&[0x68, 14, 0, 0, 2, 0, 100, 1, 0x47, 0, 1, 0, 0, 0, 0, 20])
            .await
            .unwrap();
        peer
    });
    assert!(session
        .execute(Iec104Command::Interrogate.request())
        .await
        .is_err());
    let _peer = station.await.unwrap();
    assert!(!snapshot(session.as_mut()).await.connected());
}

#[tokio::test]
async fn unanswered_gi_closes_session_instead_of_retaining_busy_state() {
    let (mut session, mut peer, _) = pair().await;
    let station = tokio::spawn(async move {
        next_i(&mut peer).await;
        peer.write_all(&[0x68, 4, 1, 0, 2, 0]).await.unwrap();
        while let Ok(Ok(())) = timeout(Duration::from_secs(2), async {
            let mut b = [0; 6];
            peer.read_exact(&mut b).await?;
            if b == TEST_ACT {
                peer.write_all(TEST_CON).await?;
            }
            Ok::<_, std::io::Error>(())
        })
        .await
        {}
    });
    assert!(
        timeout(WAIT, session.execute(Iec104Command::Interrogate.request()))
            .await
            .unwrap()
            .is_err()
    );
    assert!(!snapshot(session.as_mut()).await.connected());
    station.await.unwrap();
}

#[tokio::test]
async fn write_and_pause_requests_are_rejected_before_sending() {
    let (mut session, _peer, _) = pair().await;
    let mut request = Iec104Command::Interrogate.request();
    request.operation = OperationKind::Write;
    assert!(session.execute(request).await.is_err());
    let mut request = Iec104Command::Snapshot.request();
    request.target = "iec104:stop".into();
    assert!(session.execute(request).await.is_err());
}

fn profile() -> SimulatorProfile {
    let mut profile = SimulatorProfile::new(ProtocolId::Iec104, "127.0.0.1:0");
    profile.points = [
        ("single", "1:100", "bool", DataValue::Boolean(true)),
        ("scaled", "1:101", "int16", DataValue::Signed(-42)),
        ("float", "1:102", "float32", DataValue::Float(21.5)),
    ]
    .into_iter()
    .map(|(id, address, kind, value)| {
        SimulatorDataPoint::new(
            id,
            "",
            id,
            address,
            kind,
            value,
            SimulatorPointAccess::ReadOnly,
        )
    })
    .collect();
    profile
}

#[tokio::test]
async fn local_station_interrogation_and_shutdown_use_unmodified_public_apis() {
    let station = Iec104Simulator::start(profile()).await.unwrap();
    let address = station.address();
    let mut session = Iec104Connector.connect(options(address)).await.unwrap();
    let reply = session
        .execute(Iec104Command::Interrogate.request())
        .await
        .unwrap();
    let s = Iec104Snapshot::from_value(&reply.value).unwrap();
    assert_eq!(s.points.len(), 3);
    assert_eq!(s.points[0].value, DataValue::Boolean(true));
    assert_eq!(s.points[1].value, DataValue::Signed(-42));
    assert_eq!(s.points[2].value, DataValue::Float(21.5));
    station.shutdown().await.unwrap();
    closed(session.as_mut()).await;
    let _rebound = TcpListener::bind(address).await.unwrap();
}

#[tokio::test]
async fn dropped_owner_releases_client_socket_and_station_listener() {
    let station = Iec104Simulator::start(profile()).await.unwrap();
    let address = station.address();
    let (session, mut peer, _) = pair().await;
    drop(session);
    timeout(WAIT, async {
        let mut bytes = [0; 256];
        while peer.read(&mut bytes).await.unwrap_or(0) != 0 {}
    })
    .await
    .unwrap();
    drop(station);
    timeout(WAIT, async {
        loop {
            if let Ok(listener) = TcpListener::bind(address).await {
                drop(listener);
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn cancelled_connection_releases_pending_startup_socket() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = options(listener.local_addr().unwrap());
    let task = tokio::spawn(async move { Iec104Connector.connect(endpoint).await });
    let (mut peer, _) = listener.accept().await.unwrap();
    frame(&mut peer).await;
    task.abort();
    let _ = task.await;
    let mut byte = [0];
    assert_eq!(
        timeout(WAIT, peer.read(&mut byte)).await.unwrap().unwrap(),
        0
    );
}

#[tokio::test]
async fn station_rejects_invalid_addresses_types_and_nonlocal_bind() {
    for kind in 0..5 {
        let mut p = profile();
        match kind {
            0 => p.bind = "0.0.0.0:2404".into(),
            1 => p.points[0].target = "65535:100".into(),
            2 => p.points[0].access = SimulatorPointAccess::ReadWrite,
            3 => p.points[0].data_type = "float64".into(),
            _ => p.bind = "127.0.0.2:0".into(),
        }
        assert!(Iec104Simulator::start(p).await.is_err());
    }
}

#[tokio::test]
async fn connection_rejects_tls_and_invalid_common_address() {
    for (key, value) in [("tls", "true"), ("common_address", "65535")] {
        let mut o = options("127.0.0.1:1".parse().unwrap());
        o.endpoint.options.insert(key.into(), value.into());
        assert!(Iec104Connector.connect(o).await.is_err());
    }
}

#[tokio::test]
async fn local_station_rejects_control_without_changing_data() {
    let station = Arc::new(Iec104Simulator::start(profile()).await.unwrap());
    let mut peer = TcpStream::connect(station.address()).await.unwrap();
    peer.write_all(START_ACT).await.unwrap();
    assert_eq!(frame(&mut peer).await, START_CON);
    next_i(&mut peer).await;
    peer.write_all(&[0x68, 14, 0, 0, 2, 0, 45, 1, 6, 0, 1, 0, 100, 0, 0, 0])
        .await
        .unwrap();
    let reply = next_i(&mut peer).await;
    assert_ne!(reply[8] & 0x40, 0);
    let mut session = Iec104Connector
        .connect(options(station.address()))
        .await
        .unwrap();
    let reply = session
        .execute(Iec104Command::Interrogate.request())
        .await
        .unwrap();
    assert_eq!(
        Iec104Snapshot::from_value(&reply.value).unwrap().points[0].value,
        DataValue::Boolean(true)
    );
    station.shutdown().await.unwrap();
}

#[tokio::test]
async fn slow_and_burst_telemetry_is_acknowledged_within_profile_timer() {
    let (mut session, mut peer, _) = pair().await;
    for i in 0u8..20 {
        peer.write_all(&[0x68, 14, i * 2, 0, 0, 0, 1, 1, 3, 0, 1, 0, 100 + i, 0, 0, 1])
            .await
            .unwrap();
    }
    timeout(Duration::from_millis(500), async {
        loop {
            let bytes = frame(&mut peer).await;
            if bytes == TEST_ACT {
                peer.write_all(TEST_CON).await.unwrap();
            } else if bytes[2] == 1 && bytes[4] == 40 {
                break;
            }
        }
    })
    .await
    .unwrap();
    // Wire acknowledgment precedes the adapter callback queue being drained.
    timeout(WAIT, async {
        while snapshot(session.as_mut()).await.points.len() != 20 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    session.disconnect().await.unwrap();
}

#[tokio::test]
async fn silent_peer_test_timeout_is_not_reset_by_watchdog() {
    let (mut session, _peer, listener) = pair().await;
    assert!(closed(session.as_mut()).await.message.contains("failed"));
    assert!(timeout(Duration::from_millis(300), listener.accept())
        .await
        .is_err());
}

#[tokio::test]
async fn wrong_station_test_and_negative_values_do_not_replace_telemetry() {
    let (mut session, mut peer, _) = pair().await;
    for (i, cot, ca, value) in [(0, 3, 1, 1), (1, 3, 2, 0), (2, 0x83, 1, 0), (3, 0x43, 1, 0)] {
        peer.write_all(&[
            0x68,
            14,
            i * 2,
            0,
            0,
            0,
            1,
            1,
            cot,
            0,
            ca,
            0,
            100,
            0,
            0,
            value,
        ])
        .await
        .unwrap();
    }
    timeout(WAIT, async {
        loop {
            let s = snapshot(session.as_mut()).await;
            if s.received_asdus >= 4 {
                assert_eq!(s.points.len(), 1);
                assert_eq!(s.points[0].value, DataValue::Boolean(true));
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    session.disconnect().await.unwrap();
}

#[tokio::test]
async fn termination_without_confirmation_is_not_a_completed_interrogation() {
    let (mut session, mut peer, _) = pair().await;
    let station = tokio::spawn(async move {
        next_i(&mut peer).await;
        peer.write_all(&[0x68, 14, 0, 0, 2, 0, 100, 1, 10, 0, 1, 0, 0, 0, 0, 20])
            .await
            .unwrap();
        peer
    });
    assert!(session
        .execute(Iec104Command::Interrogate.request())
        .await
        .is_err());
    let _peer = station.await.unwrap();
}

#[tokio::test]
async fn live_station_updates_are_spontaneous_typed_and_do_not_change_initial_profile() {
    use rustman_iot_api::iec104::Iec104StationUpdate;
    let initial = profile();
    let station = Iec104Simulator::start(initial.clone()).await.unwrap();
    let mut session = Iec104Connector
        .connect(options(station.address()))
        .await
        .unwrap();
    session
        .execute(Iec104Command::Interrogate.request())
        .await
        .unwrap();
    station
        .update(Iec104StationUpdate {
            target: "1:101".into(),
            value: DataValue::Signed(-456),
            quality: 0x80,
        })
        .await
        .unwrap();
    timeout(WAIT, async {
        loop {
            let s = snapshot(session.as_mut()).await;
            if s.points.iter().any(|p| {
                p.ioa == 101
                    && p.value == DataValue::Signed(-456)
                    && p.quality == "0x80"
                    && p.cause == "SpontaneousData"
            }) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    for update in [
        Iec104StationUpdate {
            target: "1:999".into(),
            value: DataValue::Signed(1),
            quality: 0,
        },
        Iec104StationUpdate {
            target: "1:101".into(),
            value: DataValue::Signed(999_999),
            quality: 0,
        },
        Iec104StationUpdate {
            target: "1:100".into(),
            value: DataValue::Boolean(false),
            quality: 1,
        },
    ] {
        assert!(station.update(update).await.is_err());
    }
    station.shutdown().await.unwrap();
    assert!(station
        .update(Iec104StationUpdate {
            target: "1:101".into(),
            value: DataValue::Signed(1),
            quality: 0
        })
        .await
        .is_err());
    let restarted = Iec104Simulator::start(initial).await.unwrap();
    let mut session = Iec104Connector
        .connect(options(restarted.address()))
        .await
        .unwrap();
    let reply = session
        .execute(Iec104Command::Interrogate.request())
        .await
        .unwrap();
    assert_eq!(
        Iec104Snapshot::from_value(&reply.value).unwrap().points[1].value,
        DataValue::Signed(-42)
    );
    restarted.shutdown().await.unwrap();
}

#[tokio::test]
async fn periodic_station_updates_preserve_quality_and_stop_with_the_worker() {
    use rustman_iot_api::simulation::{SimulationAction, SimulationControl, SimulationPhase, SimulationRule};
    use rustman_iot_simulator::simulation::SimulationRuntime;
    let mut p = profile();
    p.options.insert("quality".into(), DataValue::Unsigned(128));
    for (point, value) in p.points.iter_mut().zip(["false", "-41", "21.6"]) {
        point.simulation = SimulationRule::Sequence { interval_ms: 500, values: vec![value.into()], repeat: false };
    }
    let points = p.points.clone();
    let station = Iec104Simulator::start(p).await.unwrap();
    let address = station.address();
    let runtime = SimulationRuntime::spawn(points, station.simulation_target()).unwrap();
    let mut session = Iec104Connector.connect(options(address)).await.unwrap();
    let initial = runtime.snapshot();
    assert!(!initial.capabilities.observed_values);
    runtime.control(SimulationControl { instance_id: initial.instance_id, revision: initial.revision,
        point_ids: initial.points.into_iter().map(|p| p.point_id).collect(), action: SimulationAction::Start }).await.unwrap();
    timeout(WAIT, async {
        loop {
            let s = snapshot(session.as_mut()).await;
            if s.points.len() == 3 && s.points.iter().all(|p| p.cause == "SpontaneousData" && p.quality == "0x80")
                && s.points[0].value == DataValue::Boolean(false) && s.points[1].value == DataValue::Signed(-41) { break; }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }).await.unwrap();
    assert!(runtime.snapshot().points.iter().all(|p| p.observed.is_none()));
    timeout(WAIT, async {
        loop {
            if runtime
                .snapshot()
                .points
                .iter()
                .all(|p| p.phase == SimulationPhase::Completed)
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let completed = runtime.snapshot();
    assert!(completed.points.iter().all(|p| p.phase == SimulationPhase::Completed));
    runtime.control(SimulationControl { instance_id: completed.instance_id, revision: completed.revision,
        point_ids: vec!["scaled".into()], action: SimulationAction::Reset }).await.unwrap();
    let reply = session.execute(Iec104Command::Interrogate.request()).await.unwrap();
    assert_eq!(Iec104Snapshot::from_value(&reply.value).unwrap().points[1].value, DataValue::Signed(-42));
    runtime.shutdown().await.unwrap();
    station.shutdown().await.unwrap();
    let _rebound = TcpListener::bind(address).await.unwrap();
    assert!(!closed(session.as_mut()).await.connected());
}

#[tokio::test]
async fn station_rejects_clock_reset_and_counter_system_commands() {
    let station = Iec104Simulator::start(profile()).await.unwrap();
    for (kind, payload) in [
        (103, vec![0, 0, 0, 0, 1, 1, 26]),
        (105, vec![1]),
        (101, vec![5]),
    ] {
        let mut peer = TcpStream::connect(station.address()).await.unwrap();
        peer.write_all(START_ACT).await.unwrap();
        assert_eq!(frame(&mut peer).await, START_CON);
        next_i(&mut peer).await;
        let mut request = vec![
            0x68,
            u8::try_from(13 + payload.len()).unwrap(),
            0,
            0,
            2,
            0,
            kind,
            1,
            6,
            0,
            1,
            0,
            0,
            0,
            0,
        ];
        request.extend(payload);
        peer.write_all(&request).await.unwrap();
        let reply = next_i(&mut peer).await;
        assert_eq!(reply[6], kind);
        assert_eq!(reply[8], 0x47);
    }
    station.shutdown().await.unwrap();
}

#[path = "basic/controls.rs"]
mod controls;
