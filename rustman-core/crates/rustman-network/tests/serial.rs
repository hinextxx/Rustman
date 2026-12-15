#![cfg(all(unix, feature = "serial"))]
use rustman_network::SerialAdapter;
use rustman_protocol_api::*;
use rustman_serial::{open, test_support::SocatPair};
use std::{future::Future, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    sync::mpsc,
};

async fn received(rx: &mut mpsc::Receiver<ProtocolEvent>, size: usize) -> Vec<u8> {
    tokio::time::timeout(Duration::from_secs(3), async {
        let mut bytes = Vec::new();
        while bytes.len() < size {
            match rx.recv().await.unwrap() {
                ProtocolEvent::MessageReceived { payload, .. } => bytes.extend(payload),
                ProtocolEvent::Error { message, .. } => panic!("{message}"),
                _ => {}
            }
        }
        bytes
    })
    .await
    .unwrap()
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "Requires owned socat PTYs; run verify-serial.sh"]
async fn serial_socat_binary_duplex_exclusive_and_reopen() {
    let pair = SocatPair::spawn();
    let mut peer = open(&pair.config(true)).unwrap();
    let mut adapter = SerialAdapter::default();
    let id = SessionId::new("serial-test").unwrap();
    let (tx, mut rx) = mpsc::channel(16);
    adapter
        .connect(
            id.clone(),
            ProtocolConfig::Serial(SerialConnectionConfig {
                port: pair.config(false),
                timeout_ms: 1000,
            }),
            tx.clone(),
        )
        .await
        .unwrap();
    assert!(
        open(&pair.config(false)).is_err(),
        "device must be exclusive"
    );
    let payload = vec![0, 255, 13, 10, 128, 65];
    adapter
        .execute(
            &id,
            ProtocolOperation::SerialSend {
                payload: payload.clone(),
            },
            tx.clone(),
        )
        .await
        .unwrap();
    let mut actual = vec![0; payload.len()];
    tokio::time::timeout(Duration::from_secs(2), peer.read_exact(&mut actual))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(actual, payload);
    peer.write_all(&payload).await.unwrap();
    assert_eq!(received(&mut rx, payload.len()).await, payload);
    adapter.disconnect(&id, tx.clone()).await.unwrap();
    drop(open(&pair.config(false)).unwrap());
    adapter
        .connect(
            id.clone(),
            ProtocolConfig::Serial(SerialConnectionConfig {
                port: pair.config(false),
                timeout_ms: 1000,
            }),
            tx.clone(),
        )
        .await
        .unwrap();
    adapter.shutdown(tx).await.unwrap();
    drop(open(&pair.config(false)).unwrap());
}
#[tokio::test]
#[ignore = "Requires owned socat PTYs; run verify-serial.sh"]
async fn serial_socat_external_cancel_releases_port() {
    let pair = SocatPair::spawn();
    let _peer = open(&pair.config(true)).unwrap();
    let mut adapter = SerialAdapter::default();
    let id = SessionId::new("cancel").unwrap();
    let (tx, _rx) = mpsc::channel(16);
    adapter
        .connect(
            id.clone(),
            ProtocolConfig::Serial(SerialConnectionConfig {
                port: pair.config(false),
                timeout_ms: 5000,
            }),
            tx.clone(),
        )
        .await
        .unwrap();
    {
        let send = adapter.execute(
            &id,
            ProtocolOperation::SerialSend {
                payload: vec![0xff; 65536],
            },
            tx.clone(),
        );
        tokio::pin!(send);
        // Poll admission once, then drop the future before the task can acknowledge.
        assert!(
            std::future::poll_fn(|cx| std::task::Poll::Ready(send.as_mut().poll(cx)))
                .await
                .is_pending()
        );
    }
    adapter.disconnect(&id, tx).await.unwrap();
    drop(open(&pair.config(false)).unwrap());
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "Requires owned socat PTYs; run verify-serial.sh"]
async fn serial_socat_receive_backpressure_closes_without_unbounded_queue() {
    let pair = SocatPair::spawn();
    let mut peer = open(&pair.config(true)).unwrap();
    let mut adapter = SerialAdapter::default();
    let id = SessionId::new("backpressure").unwrap();
    let (tx, mut rx) = mpsc::channel(1);
    adapter
        .connect(
            id.clone(),
            ProtocolConfig::Serial(SerialConnectionConfig {
                port: pair.config(false),
                timeout_ms: 100,
            }),
            tx.clone(),
        )
        .await
        .unwrap();
    // Leave Connected in the one-slot queue, forcing receive admission to fail.
    peer.write_all(b"pressure").await.unwrap();
    tokio::time::sleep(Duration::from_millis(60)).await;
    rx.recv().await.unwrap();
    let error = tokio::time::timeout(Duration::from_secs(2), rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(
        error,
        ProtocolEvent::Error {
            affects_connection: true,
            ..
        }
    ));
    let terminal = tokio::time::timeout(Duration::from_secs(2), rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(
        terminal,
        ProtocolEvent::ConnectionStateChanged {
            state: ConnectionState::Disconnected,
            ..
        }
    ));
    adapter.shutdown(tx).await.unwrap();
    drop(open(&pair.config(false)).unwrap());
}
#[tokio::test]
async fn serial_invalid_and_missing_devices_fail_without_creating_sessions() {
    let mut adapter = SerialAdapter::default();
    let id = SessionId::new("missing").unwrap();
    let (tx, _) = mpsc::channel(4);
    let config = SerialConnectionConfig {
        port: SerialConfig {
            device: "/dev/rustman-device-does-not-exist".into(),
            ..Default::default()
        },
        timeout_ms: 100,
    };
    assert!(adapter
        .connect(id, ProtocolConfig::Serial(config), tx.clone())
        .await
        .is_err());
    assert!(adapter
        .validate_operation(&ProtocolOperation::SerialSend {
            payload: vec![0; 65537]
        })
        .is_err());
    adapter.shutdown(tx).await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "Requires owned socat PTYs; run verify-serial.sh"]
async fn serial_socat_send_deadline_closes_a_blocked_port() {
    let pair = SocatPair::spawn();
    let _peer = open(&pair.config(true)).unwrap();
    let mut adapter = SerialAdapter::default();
    let id = SessionId::new("deadline").unwrap();
    let (tx, _rx) = mpsc::channel(16);
    adapter
        .connect(
            id.clone(),
            ProtocolConfig::Serial(SerialConnectionConfig {
                port: pair.config(false),
                timeout_ms: 30,
            }),
            tx.clone(),
        )
        .await
        .unwrap();
    let mut failed = false;
    for _ in 0..64 {
        if adapter
            .execute(
                &id,
                ProtocolOperation::SerialSend {
                    payload: vec![0xff; 65536],
                },
                tx.clone(),
            )
            .await
            .is_err()
        {
            failed = true;
            break;
        }
    }
    assert!(
        failed,
        "An unread PTY must eventually fill its bounded OS buffers"
    );
    adapter.shutdown(tx).await.unwrap();
    drop(open(&pair.config(false)).unwrap());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "Requires owned socat PTYs; run verify-serial.sh"]
async fn serial_socat_application_session_maps_events_and_shutdown() {
    use rustman_application::sessions::network_sessions;
    use rustman_protocol_runtime::{spawn_protocol_runtime, AdapterRegistration};
    let pair = SocatPair::spawn();
    let mut peer = open(&pair.config(true)).unwrap();
    let (runtime, source) =
        spawn_protocol_runtime(vec![AdapterRegistration::of::<SerialAdapter>()]);
    let (sessions, mut events) = network_sessions(runtime, source);
    let id = SessionId::new("serial-view").unwrap();
    sessions
        .send(ProtocolCommand::Connect {
            session_id: id.clone(),
            config: ProtocolConfig::Serial(SerialConnectionConfig {
                port: pair.config(false),
                timeout_ms: 1000,
            }),
        })
        .unwrap();
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if matches!(
                events.recv().await.unwrap(),
                ProtocolEvent::ConnectionStateChanged {
                    state: ConnectionState::Connected,
                    ..
                }
            ) {
                break;
            }
        }
    })
    .await
    .unwrap();
    assert_eq!(
        sessions.snapshot(&id).unwrap().state,
        ConnectionState::Connected
    );
    peer.write_all(&[0, 255, 128]).await.unwrap();
    let mut bytes = Vec::new();
    tokio::time::timeout(Duration::from_secs(3), async {
        while bytes.len() < 3 {
            if let ProtocolEvent::MessageReceived {
                session_id,
                kind,
                payload,
                ..
            } = events.recv().await.unwrap()
            {
                assert_eq!(session_id, id);
                assert_eq!(kind, ProtocolKind::Serial);
                bytes.extend(payload);
            }
        }
    })
    .await
    .unwrap();
    assert_eq!(bytes, [0, 255, 128]);
    sessions.shutdown().await.unwrap();
    drop(open(&pair.config(false)).unwrap());
}
