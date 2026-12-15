use std::{net::SocketAddr, sync::Arc, time::Duration};

use async_trait::async_trait;
use iec104::{
    asdu::Asdu,
    client::{Client, ClientCallback},
    config::{ClientConfig, ProtocolConfig, ServerConfig},
    rtu_server::{RejectAllCommands, RtuSystemHandlers, start_rtu_server_ephemeral},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::mpsc,
    time::timeout,
};

const WAIT: Duration = Duration::from_secs(2);
const QUIET: Duration = Duration::from_millis(180);
const START_ACT: [u8; 6] = [0x68, 4, 7, 0, 0, 0];
const START_CON: [u8; 6] = [0x68, 4, 11, 0, 0, 0];
const STOP_ACT: [u8; 6] = [0x68, 4, 19, 0, 0, 0];
const STOP_CON: [u8; 6] = [0x68, 4, 35, 0, 0, 0];
const TEST_ACT: [u8; 6] = [0x68, 4, 67, 0, 0, 0];
const TEST_CON: [u8; 6] = [0x68, 4, 131, 0, 0, 0];
// M_SP_NA_1, one object, spontaneous COT, CA=1, IOA=100, ON with good quality.
const POINT: [u8; 16] = [0x68, 14, 0, 0, 0, 0, 1, 1, 3, 0, 1, 0, 100, 0, 0, 1];

#[derive(Debug)]
enum Event {
    Started,
    Stopped,
    Data(Asdu),
    Error,
}

struct Collector(mpsc::Sender<Event>);

#[async_trait]
impl ClientCallback for Collector {
    async fn on_new_objects(&self, asdu: Asdu) {
        self.0
            .try_send(Event::Data(asdu))
            .expect("bounded test collector");
    }

    async fn on_connection_started(&self) {
        let _ = self.0.try_send(Event::Started);
    }

    async fn on_connection_stopped(&self) {
        let _ = self.0.try_send(Event::Stopped);
    }

    async fn on_error(&self, _: iec104::error::Error) {
        let _ = self.0.try_send(Event::Error);
    }
}

async fn frame(peer: &mut TcpStream) -> Vec<u8> {
    timeout(WAIT, async {
        let mut header = [0; 2];
        peer.read_exact(&mut header).await.expect("frame header");
        assert_eq!(header[0], 0x68);
        assert!((4..=253).contains(&header[1]));
        let mut bytes = vec![0; usize::from(header[1]) + 2];
        bytes[..2].copy_from_slice(&header);
        peer.read_exact(&mut bytes[2..])
            .await
            .expect("frame payload");
        bytes
    })
    .await
    .expect("frame timeout")
}

fn config(address: SocketAddr) -> ClientConfig {
    ClientConfig {
        address: address.ip().to_string(),
        port: address.port(),
        protocol: ProtocolConfig {
            t0: Duration::from_millis(100),
            t1: Duration::from_millis(600),
            t2: Duration::from_millis(400),
            t3: Duration::from_secs(30),
            k: 3,
            w: 2,
            max_pending_outgoing_asdu: 8,
            originator_address: 0,
        },
        tls: None,
    }
}

async fn connected() -> (
    Client<Collector>,
    TcpStream,
    TcpListener,
    mpsc::Receiver<Event>,
) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (tx, rx) = mpsc::channel(64);
    let mut client = Client::new(config(listener.local_addr().unwrap()), Collector(tx));
    client.connect().await.unwrap();
    let (peer, _) = timeout(WAIT, listener.accept()).await.unwrap().unwrap();
    (client, peer, listener, rx)
}

async fn started() -> (
    Client<Collector>,
    TcpStream,
    TcpListener,
    mpsc::Receiver<Event>,
) {
    let (mut client, mut peer, listener, mut rx) = connected().await;
    client.start_receiving().await.unwrap();
    assert_eq!(frame(&mut peer).await, START_ACT);
    peer.write_all(&START_CON).await.unwrap();
    assert!(matches!(
        timeout(WAIT, rx.recv()).await.unwrap(),
        Some(Event::Started)
    ));
    (client, peer, listener, rx)
}

async fn next_data(rx: &mut mpsc::Receiver<Event>) -> Asdu {
    timeout(WAIT, async {
        loop {
            match rx.recv().await.expect("client event") {
                Event::Data(asdu) => return asdu,
                Event::Error => panic!("protocol failed before delivering data"),
                _ => {}
            }
        }
    })
    .await
    .expect("data timeout")
}

#[tokio::test]
async fn drop_connected_client_releases_peer() {
    let (client, mut peer, _, _) = connected().await;
    drop(client);
    let mut byte = [0];
    assert_eq!(
        timeout(WAIT, peer.read(&mut byte)).await.unwrap().unwrap(),
        0
    );
}

#[tokio::test]
async fn drop_started_client_releases_peer() {
    let (client, mut peer, _, _) = started().await;
    drop(client);
    let mut byte = [0];
    assert_eq!(
        timeout(WAIT, peer.read(&mut byte)).await.unwrap().unwrap(),
        0
    );
}

#[tokio::test]
async fn failed_link_does_not_automatically_reconnect() {
    let (_client, peer, listener, mut rx) = started().await;
    drop(peer);
    assert!(matches!(
        timeout(WAIT, rx.recv()).await.unwrap(),
        Some(Event::Error)
    ));
    assert!(
        timeout(QUIET, listener.accept()).await.is_err(),
        "unrequested reconnect"
    );
}

#[tokio::test]
async fn dropping_rtu_releases_listener_and_active_connection() {
    let (rtu, address) = start_rtu_server_ephemeral(
        ServerConfig::default(),
        Vec::<iec104::rtu_server::RtuInitialPoint>::new(),
        Arc::new(RejectAllCommands),
        RtuSystemHandlers::default(),
    )
    .await
    .unwrap();
    let mut peer = TcpStream::connect(address).await.unwrap();
    peer.write_all(&START_ACT).await.unwrap();
    assert_eq!(frame(&mut peer).await, START_CON);
    let _initialization = frame(&mut peer).await;
    drop(rtu);
    let mut byte = [0];
    assert_eq!(
        timeout(WAIT, peer.read(&mut byte)).await.unwrap().unwrap(),
        0
    );
    let listener = TcpListener::bind(address)
        .await
        .expect("station port released");
    drop(listener);
}

#[tokio::test]
async fn acknowledgment_occurs_at_w_not_after_w() {
    let (_client, mut peer, _, mut rx) = started().await;
    let mut second = POINT;
    second[2] = 2;
    peer.write_all(&[POINT.as_slice(), second.as_slice()].concat())
        .await
        .unwrap();
    next_data(&mut rx).await;
    next_data(&mut rx).await;
    assert_eq!(
        timeout(QUIET, frame(&mut peer))
            .await
            .expect("w threshold ack"),
        [0x68, 4, 1, 0, 4, 0]
    );
}

#[tokio::test]
async fn fragmented_and_coalesced_delivery_preserves_objects() {
    let (_client, mut peer, _, mut rx) = started().await;
    for byte in &POINT[..8] {
        peer.write_all(&[*byte]).await.unwrap();
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    let mut second = POINT;
    second[2] = 2;
    second[12] = 101;
    peer.write_all(&[&POINT[8..], &second].concat())
        .await
        .unwrap();
    assert_eq!(next_data(&mut rx).await.address_field, 1);
    assert_eq!(next_data(&mut rx).await.address_field, 1);
}

#[tokio::test]
async fn stop_start_preserves_receive_sequence_on_same_tcp_connection() {
    let (mut client, mut peer, _, mut rx) = started().await;
    peer.write_all(&POINT).await.unwrap();
    next_data(&mut rx).await;
    client.stop_receiving().await.unwrap();
    assert_eq!(frame(&mut peer).await, STOP_ACT);
    assert_eq!(frame(&mut peer).await, [0x68, 4, 1, 0, 2, 0]);
    peer.write_all(&STOP_CON).await.unwrap();
    assert!(matches!(
        timeout(WAIT, rx.recv()).await.unwrap(),
        Some(Event::Stopped)
    ));
    client.start_receiving().await.unwrap();
    assert_eq!(frame(&mut peer).await, START_ACT);
    peer.write_all(&START_CON).await.unwrap();
    assert!(matches!(
        timeout(WAIT, rx.recv()).await.unwrap(),
        Some(Event::Started)
    ));
    let mut second = POINT;
    second[2] = 2;
    peer.write_all(&second).await.unwrap();
    next_data(&mut rx).await;
}

#[tokio::test]
async fn test_frame_has_matching_confirmation() {
    let (mut client, mut peer, _, _) = started().await;
    client.send_test_frame().await.unwrap();
    assert_eq!(frame(&mut peer).await, TEST_ACT);
    peer.write_all(&TEST_CON).await.unwrap();
    peer.write_all(&TEST_ACT).await.unwrap();
    assert_eq!(frame(&mut peer).await, TEST_CON);
}

#[tokio::test]
async fn malformed_apdu_fails_without_new_connection() {
    let (_client, mut peer, listener, mut rx) = started().await;
    peer.write_all(&[0x68, 0xff, 0]).await.unwrap();
    assert!(matches!(
        timeout(WAIT, rx.recv()).await.unwrap(),
        Some(Event::Error)
    ));
    assert!(
        timeout(QUIET, listener.accept()).await.is_err(),
        "malformed peer was retried"
    );
}

#[tokio::test]
async fn unanswered_test_frame_expires_without_reconnect() {
    let (mut client, mut peer, listener, mut rx) = started().await;
    client.send_test_frame().await.unwrap();
    assert_eq!(frame(&mut peer).await, TEST_ACT);
    assert!(matches!(
        timeout(WAIT, rx.recv()).await.unwrap(),
        Some(Event::Error)
    ));
    assert!(
        timeout(QUIET, listener.accept()).await.is_err(),
        "timeout triggered reconnect"
    );
}

#[tokio::test]
async fn start_confirmation_and_first_point_can_share_one_tcp_read() {
    let (mut client, mut peer, _, mut rx) = connected().await;
    client.start_receiving().await.unwrap();
    assert_eq!(frame(&mut peer).await, START_ACT);
    peer.write_all(&[START_CON.as_slice(), POINT.as_slice()].concat())
        .await
        .unwrap();
    assert!(matches!(
        timeout(WAIT, rx.recv()).await.unwrap(),
        Some(Event::Started)
    ));
    next_data(&mut rx).await;
}

#[tokio::test]
async fn fragmented_frame_survives_concurrent_test_command() {
    let (mut client, mut peer, _, mut rx) = started().await;
    peer.write_all(&POINT[..5]).await.unwrap();
    tokio::time::sleep(Duration::from_millis(20)).await;
    client.send_test_frame().await.unwrap();
    assert_eq!(frame(&mut peer).await, TEST_ACT);
    peer.write_all(&[&POINT[5..], &TEST_CON].concat())
        .await
        .unwrap();
    next_data(&mut rx).await;
}

#[tokio::test]
async fn wrong_send_sequence_closes_without_recovery() {
    let (_client, mut peer, listener, mut rx) = started().await;
    let mut invalid = POINT;
    invalid[2] = 4;
    peer.write_all(&invalid).await.unwrap();
    assert!(matches!(
        timeout(WAIT, rx.recv()).await.unwrap(),
        Some(Event::Error)
    ));
    assert!(timeout(QUIET, listener.accept()).await.is_err());
}

#[tokio::test]
async fn future_acknowledgment_closes_without_recovery() {
    let (_client, mut peer, listener, mut rx) = started().await;
    peer.write_all(&[0x68, 4, 1, 0, 2, 0]).await.unwrap();
    assert!(matches!(
        timeout(WAIT, rx.recv()).await.unwrap(),
        Some(Event::Error)
    ));
    assert!(timeout(QUIET, listener.accept()).await.is_err());
}

#[tokio::test]
async fn test_confirmation_cannot_cancel_pending_stop_timeout() {
    let (mut client, mut peer, _, mut rx) = started().await;
    client.send_test_frame().await.unwrap();
    assert_eq!(frame(&mut peer).await, TEST_ACT);
    client.stop_receiving().await.unwrap();
    assert_eq!(frame(&mut peer).await, STOP_ACT);
    let _ack = frame(&mut peer).await;
    peer.write_all(&TEST_CON).await.unwrap();
    assert!(matches!(
        timeout(WAIT, rx.recv()).await.unwrap(),
        Some(Event::Error)
    ));
}

#[tokio::test]
async fn unsolicited_stop_confirmation_is_not_a_successful_stop() {
    let (_client, mut peer, _, mut rx) = started().await;
    peer.write_all(&STOP_CON).await.unwrap();
    assert!(matches!(
        timeout(WAIT, rx.recv()).await.unwrap(),
        Some(Event::Error)
    ));
}

#[tokio::test]
async fn server_preserves_sequence_after_stop_start() {
    let (rtu, address) = start_rtu_server_ephemeral(
        ServerConfig::default(),
        Vec::<iec104::rtu_server::RtuInitialPoint>::new(),
        Arc::new(RejectAllCommands),
        RtuSystemHandlers::default(),
    )
    .await
    .unwrap();
    let mut peer = TcpStream::connect(address).await.unwrap();
    peer.write_all(&START_ACT).await.unwrap();
    assert_eq!(frame(&mut peer).await, START_CON);
    let initial = frame(&mut peer).await;
    assert_eq!(&initial[2..4], &[0, 0]);
    peer.write_all(&[0x68, 4, 1, 0, 2, 0]).await.unwrap();
    peer.write_all(&STOP_ACT).await.unwrap();
    assert_eq!(frame(&mut peer).await, STOP_CON);
    peer.write_all(&START_ACT).await.unwrap();
    assert_eq!(frame(&mut peer).await, START_CON);
    let next = frame(&mut peer).await;
    assert_eq!(&next[2..4], &[2, 0], "server reset its send counter");
    drop(rtu);
}

#[tokio::test]
async fn receive_sequence_wraps_at_32768_with_prompt_acks() {
    struct Sink;
    #[async_trait]
    impl ClientCallback for Sink {
        async fn on_new_objects(&self, _: Asdu) {}
    }
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut client = Client::new(config(listener.local_addr().unwrap()), Sink);
    client.connect().await.unwrap();
    let (mut peer, _) = listener.accept().await.unwrap();
    client.start_receiving().await.unwrap();
    assert_eq!(frame(&mut peer).await, START_ACT);
    peer.write_all(&START_CON).await.unwrap();
    for index in (0u16..=32768).step_by(2) {
        let mut first = POINT;
        first[2..4].copy_from_slice(&(index.wrapping_mul(2)).to_le_bytes());
        let mut second = POINT;
        second[2..4].copy_from_slice(&(index.wrapping_add(1).wrapping_mul(2)).to_le_bytes());
        peer.write_all(&[first.as_slice(), second.as_slice()].concat())
            .await
            .unwrap();
        let ack = timeout(QUIET, frame(&mut peer))
            .await
            .expect("prompt w-threshold acknowledgment is required before testing wraparound");
        assert_eq!(
            &ack[4..],
            &(index.wrapping_add(2).wrapping_mul(2)).to_le_bytes()
        );
    }
}

#[test]
fn malformed_s_frame_reserved_bit_is_rejected() {
    assert!(iec104::apdu::Apdu::from_bytes(&[0x68, 4, 1, 0, 1, 0]).is_err());
}

#[test]
fn bounded_type_and_length_corpus_never_panics() {
    for type_id in 0..=u8::MAX {
        for vsq in [0, 1, 2, 127, 128, 129, 130, 255] {
            for length in 4u8..=253 {
                let mut bytes = vec![0; usize::from(length) + 2];
                bytes[0] = 0x68;
                bytes[1] = length;
                if bytes.len() > 6 {
                    bytes[6] = type_id;
                }
                if bytes.len() > 7 {
                    bytes[7] = vsq;
                }
                if bytes.len() > 8 {
                    bytes[8] = 3;
                }
                assert!(
                    std::panic::catch_unwind(|| iec104::apdu::Apdu::from_bytes(&bytes)).is_ok(),
                    "panic decoding type {type_id}, VSQ {vsq}, length {length}"
                );
            }
        }
    }
}
