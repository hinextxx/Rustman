use super::*;
use rustman_iot_api::iec104::{Iec104Control, Iec104OperationState};

fn controls() -> Vec<(Iec104Control, Vec<u8>, DataValue)> {
    vec![
        (
            Iec104Control::Single {
                ioa: 100,
                value: false,
            },
            vec![45, 1, 6, 0, 1, 0, 100, 0, 0, 0],
            DataValue::Boolean(false),
        ),
        (
            Iec104Control::Double { ioa: 103, value: 2 },
            vec![46, 1, 6, 0, 1, 0, 103, 0, 0, 2],
            DataValue::Unsigned(2),
        ),
        (
            Iec104Control::FloatSetpoint {
                ioa: 102,
                value: 25.5,
            },
            vec![50, 1, 6, 0, 1, 0, 102, 0, 0, 0, 0, 204, 65, 0],
            DataValue::Float(25.5),
        ),
    ]
}

fn reply(request: &[u8], sequence: u8, cot: u8) -> Vec<u8> {
    let mut frame = request.to_vec();
    frame[2..6].copy_from_slice(&[sequence * 2, 0, 2, 0]);
    frame[8] = cot;
    frame
}

async fn execute(session: &mut dyn ProtocolSession, control: Iec104Control) -> Iec104Snapshot {
    let response = timeout(
        WAIT,
        session.execute(Iec104Command::Control(control).request()),
    )
    .await
    .unwrap()
    .unwrap();
    Iec104Snapshot::from_value(&response.value).unwrap()
}

#[tokio::test]
async fn direct_single_double_and_float_have_independent_golden_frames_and_termination() {
    for (control, golden, _) in controls() {
        let (mut session, mut peer, _) = pair_with_controls(true).await;
        let station = tokio::spawn(async move {
            let request = next_i(&mut peer).await;
            assert_eq!(&request[6..], golden);
            peer.write_all(&reply(&request, 0, 7)).await.unwrap();
            peer.write_all(&reply(&request, 1, 10)).await.unwrap();
            peer
        });
        let result = execute(session.as_mut(), control).await;
        let _peer = station.await.unwrap();
        assert_eq!(result.operation, Iec104OperationState::Completed);
        assert!(result.connected());
        session.disconnect().await.unwrap();
    }
}

#[tokio::test]
async fn direct_controls_require_explicit_connection_permission_and_valid_values() {
    let (mut session, _peer, _) = pair().await;
    assert!(!snapshot(session.as_mut()).await.controls_enabled);
    assert!(session
        .execute(Iec104Command::Control(controls()[0].0.clone()).request())
        .await
        .is_err());
    let (mut session, _peer, _) = pair_with_controls(true).await;
    for control in [
        Iec104Control::Single {
            ioa: 0,
            value: true,
        },
        Iec104Control::Double { ioa: 100, value: 3 },
    ] {
        assert!(session
            .execute(Iec104Command::Control(control).request())
            .await
            .is_err());
    }
    assert_eq!(
        snapshot(session.as_mut()).await.operation,
        Iec104OperationState::Idle
    );
}

#[tokio::test]
async fn negative_control_confirmation_is_rejected_not_completed() {
    let (mut session, mut peer, _) = pair_with_controls(true).await;
    let station = tokio::spawn(async move {
        let request = next_i(&mut peer).await;
        peer.write_all(&reply(&request, 0, 0x47)).await.unwrap();
        peer
    });
    let result = execute(session.as_mut(), controls()[0].0.clone()).await;
    let _peer = station.await.unwrap();
    assert_eq!(result.operation, Iec104OperationState::Rejected);
    assert!(result.connected());
}

#[tokio::test]
async fn unrelated_control_replies_never_confirm_an_operation() {
    // CA, OA, IOA, value, type, test bit and SQ are independently mismatched.
    for (offset, value) in [
        (10, 2),
        (9, 1),
        (12, 101),
        (15, 1),
        (6, 46),
        (8, 0x87),
        (7, 0x81),
    ] {
        let (mut session, mut peer, listener) = pair_with_controls(true).await;
        let station = tokio::spawn(async move {
            let request = next_i(&mut peer).await;
            let mut wrong = reply(&request, 0, 7);
            wrong[offset] = value;
            peer.write_all(&wrong).await.unwrap();
            peer
        });
        let result = execute(session.as_mut(), controls()[0].0.clone()).await;
        let _peer = station.await.unwrap();
        assert_eq!(
            result.operation,
            Iec104OperationState::UnknownOutcome,
            "offset {offset}"
        );
        assert!(!result.connected());
        assert!(timeout(Duration::from_millis(100), listener.accept())
            .await
            .is_err());
    }
}

#[tokio::test]
async fn confirmation_without_termination_is_unverified_and_cannot_be_replayed() {
    let (mut session, mut peer, listener) = pair_with_controls(true).await;
    let station = tokio::spawn(async move {
        let request = next_i(&mut peer).await;
        peer.write_all(&reply(&request, 0, 7)).await.unwrap();
        peer
    });
    let control = controls()[0].0.clone();
    let result = execute(session.as_mut(), control.clone()).await;
    let mut peer = station.await.unwrap();
    assert_eq!(result.operation, Iec104OperationState::ConfirmedUnverified);
    assert!(!result.connected());
    assert!(session
        .execute(Iec104Command::Control(control).request())
        .await
        .is_err());
    timeout(WAIT, async {
        let mut bytes = Vec::new();
        peer.read_to_end(&mut bytes).await.unwrap();
        for frame in bytes.chunks(6) {
            assert_ne!(frame[2] & 1, 0, "No additional control I-frame is allowed");
        }
    })
    .await
    .unwrap();
    assert!(timeout(Duration::from_millis(150), listener.accept())
        .await
        .is_err());
}

#[tokio::test]
async fn eof_or_termination_without_confirmation_is_unknown_not_success() {
    for termination in [false, true] {
        let (mut session, mut peer, listener) = pair_with_controls(true).await;
        let station = tokio::spawn(async move {
            let request = next_i(&mut peer).await;
            if termination {
                peer.write_all(&reply(&request, 0, 10)).await.unwrap();
            }
        });
        let result = execute(session.as_mut(), controls()[0].0.clone()).await;
        station.await.unwrap();
        assert_eq!(result.operation, Iec104OperationState::UnknownOutcome);
        assert!(!result.connected());
        assert!(timeout(Duration::from_millis(150), listener.accept())
            .await
            .is_err());
    }
}

fn writable_profile() -> SimulatorProfile {
    let mut p = profile();
    p.options
        .insert("allow_controls".into(), DataValue::Boolean(true));
    for point in &mut p.points {
        if point.data_type != "int16" {
            point.access = SimulatorPointAccess::ReadWrite;
        }
    }
    p.points.push(SimulatorDataPoint::new(
        "double",
        "",
        "double",
        "1:103",
        "double-point",
        DataValue::Unsigned(1),
        SimulatorPointAccess::ReadWrite,
    ));
    p
}

#[tokio::test]
async fn upstream_local_direct_controls_change_only_live_points_without_termination() {
    let definition = writable_profile();
    let station = Iec104Simulator::start(definition.clone()).await.unwrap();
    for (control, _, expected) in controls() {
        let mut opts = options(station.address());
        opts.endpoint
            .options
            .insert("allow_controls".into(), "true".into());
        let mut session = Iec104Connector.connect(opts).await.unwrap();
        let result = execute(session.as_mut(), control.clone()).await;
        // Retained minimal reproducer of the unchanged RTU's missing ACTTERM.
        assert_eq!(result.operation, Iec104OperationState::ConfirmedUnverified);
        assert!(!result.connected());
        let mut reader = Iec104Connector
            .connect(options(station.address()))
            .await
            .unwrap();
        let response = reader
            .execute(Iec104Command::Interrogate.request())
            .await
            .unwrap();
        let result = Iec104Snapshot::from_value(&response.value).unwrap();
        assert_eq!(
            result
                .points
                .iter()
                .find(|p| p.ioa == control.ioa())
                .unwrap()
                .value,
            expected
        );
        reader.disconnect().await.unwrap();
    }
    station.shutdown().await.unwrap();
    let restarted = Iec104Simulator::start(definition).await.unwrap();
    let mut reader = Iec104Connector
        .connect(options(restarted.address()))
        .await
        .unwrap();
    let response = reader
        .execute(Iec104Command::Interrogate.request())
        .await
        .unwrap();
    assert_eq!(
        Iec104Snapshot::from_value(&response.value).unwrap().points[0].value,
        DataValue::Boolean(true)
    );
    restarted.shutdown().await.unwrap();
}

#[tokio::test]
async fn station_readonly_and_type_mismatch_controls_are_rejected() {
    for profile in [profile(), writable_profile()] {
        let station = Iec104Simulator::start(profile).await.unwrap();
        let mut opts = options(station.address());
        opts.endpoint
            .options
            .insert("allow_controls".into(), "true".into());
        let mut session = Iec104Connector.connect(opts).await.unwrap();
        let result = execute(
            session.as_mut(),
            Iec104Control::Double { ioa: 100, value: 2 },
        )
        .await;
        assert_eq!(result.operation, Iec104OperationState::Rejected);
        station.shutdown().await.unwrap();
    }
}

#[tokio::test]
async fn station_rejects_sbo_and_unsupported_qualifiers_before_model_mutation() {
    let station = Iec104Simulator::start(writable_profile()).await.unwrap();
    for qualifier in [0x80, 4] {
        let mut peer = TcpStream::connect(station.address()).await.unwrap();
        peer.write_all(START_ACT).await.unwrap();
        assert_eq!(frame(&mut peer).await, START_CON);
        next_i(&mut peer).await; // End of initialization.
        peer.write_all(&[
            0x68, 14, 0, 0, 2, 0, 45, 1, 6, 0, 1, 0, 100, 0, 0, qualifier,
        ])
        .await
        .unwrap();
        let response = next_i(&mut peer).await;
        assert_eq!(response[6], 45);
        assert_eq!(response[8], 0x47);
    }
    let mut reader = Iec104Connector
        .connect(options(station.address()))
        .await
        .unwrap();
    let response = reader
        .execute(Iec104Command::Interrogate.request())
        .await
        .unwrap();
    assert_eq!(
        Iec104Snapshot::from_value(&response.value).unwrap().points[0].value,
        DataValue::Boolean(true)
    );
    station.shutdown().await.unwrap();
}
