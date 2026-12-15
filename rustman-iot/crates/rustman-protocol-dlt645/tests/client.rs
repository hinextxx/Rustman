use dlt645_2007::Frame;
use rustman_iot_api::{
    dlt645::{Dlt645Connection, Dlt645Read, Dlt645Reading, Dlt645Transport},
    OperationKind, SerialParity, SerialSettings,
};
use rustman_iot_runtime::{ProtocolConnector, ProtocolSession};
use rustman_protocol_dlt645::Dlt645Connector;
use std::time::Duration;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
};

const RESPONSE: [u8; 20] = [
    0x68, 0x11, 0, 0, 0, 0, 0, 0x68, 0x91, 8, 0x33, 0x33, 0x34, 0x33, 0xa8, 0x35, 0x33, 0x33, 0x8a,
    0x16,
];
const REQUEST: [u8; 20] = [
    0xfe, 0xfe, 0xfe, 0xfe, 0x68, 0x11, 0, 0, 0, 0, 0, 0x68, 0x11, 4, 0x33, 0x33, 0x34, 0x33, 0xc3,
    0x16,
];
fn read() -> Dlt645Read {
    Dlt645Read {
        meter: "000000000011".into(),
        identifier: 0x0001_0000,
    }
}

async fn pair(timeout_ms: u64) -> (Box<dyn ProtocolSession>, TcpStream) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let config = Dlt645Connection {
        transport: Dlt645Transport::Tcp {
            host: "127.0.0.1".into(),
            port: listener.local_addr().unwrap().port(),
        },
        timeout_ms,
    };
    let client = Dlt645Connector
        .connect(config.options().unwrap())
        .await
        .unwrap();
    (client, listener.accept().await.unwrap().0)
}

#[tokio::test]
async fn manufacturer_read_handles_fragmentation_and_sequential_transactions() {
    let (mut client, mut peer) = pair(1500).await;
    let responder = tokio::spawn(async move {
        for _ in 0..2 {
            let mut request = [0; 20];
            peer.read_exact(&mut request).await.unwrap();
            assert_eq!(request, REQUEST);
            for chunk in RESPONSE.chunks(3) {
                peer.write_all(chunk).await.unwrap();
                tokio::task::yield_now().await;
            }
        }
    });
    for _ in 0..2 {
        let response = client.execute(read().request().unwrap()).await.unwrap();
        let reading = Dlt645Reading::from_value(&response.value).unwrap();
        assert_eq!(reading.meter, read().meter);
        assert_eq!(reading.value, Some(2.75));
        assert_eq!(reading.unit.as_deref(), Some("kWh"));
        assert_eq!(reading.raw, [0x75, 2, 0, 0]);
    }
    client.disconnect().await.unwrap();
    responder.await.unwrap();
}

#[tokio::test]
async fn reverse_energy_identifier_keeps_the_declared_bcd_scale() {
    let (mut client, mut peer) = pair(1000).await;
    // Synthetic reverse-energy counterpart; not additional manufacturer evidence.
    let responder = tokio::spawn(async move {
        let mut request = [0; 20];
        peer.read_exact(&mut request).await.unwrap();
        assert_eq!(
            request,
            [
                0xfe, 0xfe, 0xfe, 0xfe, 0x68, 0x11, 0, 0, 0, 0, 0, 0x68, 0x11, 4, 0x33, 0x33, 0x35,
                0x33, 0xc4, 0x16
            ]
        );
        peer.write_all(&[
            0x68, 0x11, 0, 0, 0, 0, 0, 0x68, 0x91, 8, 0x33, 0x33, 0x35, 0x33, 0xa8, 0x35, 0x33,
            0x33, 0x8b, 0x16,
        ])
        .await
        .unwrap();
    });
    let response = client
        .execute(
            Dlt645Read {
                identifier: 0x0002_0000,
                ..read()
            }
            .request()
            .unwrap(),
        )
        .await
        .unwrap();
    let reading = Dlt645Reading::from_value(&response.value).unwrap();
    assert!((reading.value.unwrap() - 2.75).abs() < 1e-9);
    assert_eq!(reading.unit.as_deref(), Some("kWh"));
    client.disconnect().await.unwrap();
    responder.await.unwrap();
}

#[tokio::test]
async fn mismatched_or_malformed_replies_close_without_replay() {
    for case in 0..6 {
        let (mut client, mut peer) = pair(500).await;
        let (mut frame, _) = Frame::decode(&RESPONSE).unwrap();
        match case {
            0 => frame.address = dlt645_2007::Address::from_decimal_str("000000000012").unwrap(),
            1 => frame.payload[0] = 1,
            2 => frame.payload[4] = 0xfa,
            3 => frame.control = dlt645_2007::ControlCode::from_byte(0xb1).unwrap(),
            4 => frame.payload.truncate(7),
            _ => frame.control = dlt645_2007::ControlCode::from_byte(0xd1).unwrap(),
        }
        let responder = tokio::spawn(async move {
            let mut request = [0; 20];
            peer.read_exact(&mut request).await.unwrap();
            peer.write_all(&frame.encode(false)).await.unwrap();
            assert_eq!(peer.read(&mut [0; 1]).await.unwrap(), 0);
        });
        assert!(
            client.execute(read().request().unwrap()).await.is_err(),
            "case {case}"
        );
        assert!(client
            .execute(read().request().unwrap())
            .await
            .unwrap_err()
            .to_string()
            .contains("Session closed"));
        tokio::time::timeout(Duration::from_secs(1), responder)
            .await
            .unwrap()
            .unwrap();
    }
}

#[tokio::test]
async fn cancellation_and_timeout_release_transport_and_require_reconnect() {
    for cancel in [false, true] {
        let (mut client, mut peer) = pair(100).await;
        let responder = tokio::spawn(async move {
            let mut request = [0; 20];
            peer.read_exact(&mut request).await.unwrap();
            assert_eq!(peer.read(&mut [0; 1]).await.unwrap(), 0);
        });
        if cancel {
            assert!(tokio::time::timeout(
                Duration::from_millis(20),
                client.execute(read().request().unwrap())
            )
            .await
            .is_err());
        } else {
            assert!(client
                .execute(read().request().unwrap())
                .await
                .unwrap_err()
                .to_string()
                .contains("timed out"));
        }
        assert!(client
            .execute(read().request().unwrap())
            .await
            .unwrap_err()
            .to_string()
            .contains("Session closed"));
        tokio::time::timeout(Duration::from_secs(1), responder)
            .await
            .unwrap()
            .unwrap();
    }
}

#[tokio::test]
async fn write_rejection_does_not_send_or_destroy_a_healthy_session() {
    let (mut client, mut peer) = pair(100).await;
    let mut request = read().request().unwrap();
    request.operation = OperationKind::Write;
    assert!(client.execute(request).await.is_err());
    assert!(
        tokio::time::timeout(Duration::from_millis(20), peer.read(&mut [0; 1]))
            .await
            .is_err()
    );
    client.disconnect().await.unwrap();
    assert_eq!(peer.read(&mut [0; 1]).await.unwrap(), 0);
}

#[tokio::test]
async fn unknown_identifiers_keep_raw_bytes_without_guessing_units() {
    let (mut client, mut peer) = pair(500).await;
    let responder = tokio::spawn(async move {
        let mut request = [0; 20];
        peer.read_exact(&mut request).await.unwrap();
        let (mut frame, _) = Frame::decode(&RESPONSE).unwrap();
        frame.payload = vec![0x78, 0x56, 0x34, 0x12, 0xff, 0xab];
        peer.write_all(&frame.encode(false)).await.unwrap();
    });
    let response = client
        .execute(
            Dlt645Read {
                meter: read().meter,
                identifier: 0x1234_5678,
            }
            .request()
            .unwrap(),
        )
        .await
        .unwrap();
    let reading = Dlt645Reading::from_value(&response.value).unwrap();
    assert_eq!(reading.raw, [0xff, 0xab]);
    assert_eq!(reading.value, None);
    assert_eq!(reading.unit, None);
    client.disconnect().await.unwrap();
    responder.await.unwrap();
}

#[tokio::test]
#[ignore = "Requires the configured external socat fixture"]
async fn socat_serial_read_and_port_release() {
    let pair = rustman_serial::test_support::SocatPair::spawn();
    let mut peer = rustman_serial::open(&pair.config(true)).unwrap();
    let config = Dlt645Connection {
        transport: Dlt645Transport::Serial {
            settings: SerialSettings {
                device: pair.a.to_string_lossy().into_owned(),
                baud_rate: 2400,
                parity: SerialParity::None,
                stop_bits: 1,
                virtual_port: true,
            },
        },
        timeout_ms: 1500,
    };
    let mut client = Dlt645Connector
        .connect(config.options().unwrap())
        .await
        .unwrap();
    let responder = tokio::spawn(async move {
        let mut request = [0; 20];
        peer.read_exact(&mut request).await.unwrap();
        assert_eq!(request, REQUEST);
        peer.write_all(&RESPONSE).await.unwrap();
        peer
    });
    let result = client.execute(read().request().unwrap()).await.unwrap();
    assert_eq!(
        Dlt645Reading::from_value(&result.value).unwrap().value,
        Some(2.75)
    );
    let _peer = responder.await.unwrap();
    client.disconnect().await.unwrap();
    let _reopened = rustman_serial::open(&pair.config(false)).unwrap();
}
