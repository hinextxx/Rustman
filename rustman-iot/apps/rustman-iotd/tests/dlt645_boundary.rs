use rustman_iot_api::{
    dlt645::{Dlt645Connection, Dlt645Read, Dlt645Reading, Dlt645Transport},
    BackendCommand, BackendResult, ProtocolId,
};
use rustman_iot_client::ChildBackendClient;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[cfg(unix)]
#[tokio::test]
#[ignore = "Requires owned socat PTYs; run verify-serial.sh"]
async fn dlt645_serial_crosses_separate_client_and_service_processes() {
    use rustman_iot_api::{
        DataValue, SerialParity, SerialSettings, SimulatorDataPoint, SimulatorPointAccess,
        SimulatorProfile,
    };
    let pair = rustman_serial::test_support::SocatPair::spawn();
    let settings = |second| SerialSettings {
        device: pair.config(second).device,
        baud_rate: 2400,
        parity: SerialParity::None,
        stop_bits: 1,
        virtual_port: true,
    };
    let mut service = ChildBackendClient::spawn(env!("CARGO_BIN_EXE_rustman-iotd")).unwrap();
    let mut client = ChildBackendClient::spawn(env!("CARGO_BIN_EXE_rustman-iotd")).unwrap();
    let mut profile = SimulatorProfile::new(ProtocolId::Dlt645, "127.0.0.1:0");
    profile.options.insert(
        "serial_settings".into(),
        DataValue::Text(serde_json::to_string(&settings(false)).unwrap()),
    );
    profile.points.push(SimulatorDataPoint::new(
        "energy",
        "",
        "Energy",
        "000000000011:00010000",
        "float64",
        DataValue::Float(2.75),
        SimulatorPointAccess::ReadOnly,
    ));
    let BackendResult::SimulatorStarted(info) = service
        .request(BackendCommand::StartConfiguredSimulator { profile })
        .await
        .unwrap()
    else {
        panic!("service")
    };
    let BackendResult::Connected { session_id } = client
        .request(BackendCommand::Connect {
            protocol: ProtocolId::Dlt645,
            options: Dlt645Connection {
                transport: Dlt645Transport::Serial {
                    settings: settings(true),
                },
                timeout_ms: 1000,
            }
            .options()
            .unwrap(),
        })
        .await
        .unwrap()
    else {
        panic!("client")
    };
    let BackendResult::Operation(reply) = client
        .request(BackendCommand::Execute {
            session_id: session_id.clone(),
            request: Dlt645Read {
                meter: "000000000011".into(),
                identifier: 0x0001_0000,
            }
            .request()
            .unwrap(),
        })
        .await
        .unwrap()
    else {
        panic!("reading")
    };
    assert!(
        (Dlt645Reading::from_value(&reply.value)
            .unwrap()
            .value
            .unwrap()
            - 2.75)
            .abs()
            < 1e-9
    );
    client
        .request(BackendCommand::Disconnect { session_id })
        .await
        .unwrap();
    client.shutdown().await.unwrap();
    service
        .request(BackendCommand::StopSimulator {
            simulator_id: info.id,
        })
        .await
        .unwrap();
    service.shutdown().await.unwrap();
    let _server_port = rustman_serial::open(&pair.config(false)).unwrap();
    let _client_port = rustman_serial::open(&pair.config(true)).unwrap();
}

#[tokio::test]
async fn dlt645_manufacturer_read_crosses_real_daemon_boundary() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let peer = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut request = [0; 20];
        stream.read_exact(&mut request).await.unwrap();
        assert_eq!(
            request,
            [
                0xfe, 0xfe, 0xfe, 0xfe, 0x68, 0x11, 0, 0, 0, 0, 0, 0x68, 0x11, 4, 0x33, 0x33, 0x34,
                0x33, 0xc3, 0x16
            ]
        );
        stream
            .write_all(&[
                0x68, 0x11, 0, 0, 0, 0, 0, 0x68, 0x91, 8, 0x33, 0x33, 0x34, 0x33, 0xa8, 0x35, 0x33,
                0x33, 0x8a, 0x16,
            ])
            .await
            .unwrap();
        assert_eq!(stream.read(&mut [0; 1]).await.unwrap(), 0);
    });
    let mut backend = ChildBackendClient::spawn(env!("CARGO_BIN_EXE_rustman-iotd")).unwrap();
    let BackendResult::Connected { session_id } = backend
        .request(BackendCommand::Connect {
            protocol: ProtocolId::Dlt645,
            options: Dlt645Connection {
                transport: Dlt645Transport::Tcp {
                    host: "127.0.0.1".into(),
                    port,
                },
                timeout_ms: 1000,
            }
            .options()
            .unwrap(),
        })
        .await
        .unwrap()
    else {
        panic!("connect")
    };
    let BackendResult::Operation(result) = backend
        .request(BackendCommand::Execute {
            session_id: session_id.clone(),
            request: Dlt645Read {
                meter: "000000000011".into(),
                identifier: 0x0001_0000,
            }
            .request()
            .unwrap(),
        })
        .await
        .unwrap()
    else {
        panic!("read")
    };
    assert_eq!(
        Dlt645Reading::from_value(&result.value).unwrap().value,
        Some(2.75)
    );
    backend
        .request(BackendCommand::Disconnect { session_id })
        .await
        .unwrap();
    peer.await.unwrap();
    backend.shutdown().await.unwrap();
}

#[tokio::test]
async fn dlt645_simulator_start_read_stop_crosses_real_daemon_boundary() {
    use rustman_iot_api::{
        ConnectionOptions, DataValue, SimulatorDataPoint, SimulatorPointAccess, SimulatorProfile,
    };
    let mut backend = ChildBackendClient::spawn(env!("CARGO_BIN_EXE_rustman-iotd")).unwrap();
    let mut profile = SimulatorProfile::new(ProtocolId::Dlt645, "127.0.0.1:0");
    profile.points.push(SimulatorDataPoint::new(
        "energy",
        "",
        "Energy",
        "000000000011:00010000",
        "float64",
        DataValue::Float(2.75),
        SimulatorPointAccess::ReadOnly,
    ));
    let BackendResult::SimulatorStarted(simulator) = backend
        .request(BackendCommand::StartConfiguredSimulator { profile })
        .await
        .unwrap()
    else {
        panic!("service")
    };
    let BackendResult::Connected { session_id } = backend
        .request(BackendCommand::Connect {
            protocol: ProtocolId::Dlt645,
            options: ConnectionOptions::new(
                simulator.endpoint.clone(),
                std::time::Duration::from_secs(2),
            ),
        })
        .await
        .unwrap()
    else {
        panic!("connect")
    };
    let BackendResult::Operation(result) = backend
        .request(BackendCommand::Execute {
            session_id: session_id.clone(),
            request: Dlt645Read {
                meter: "000000000011".into(),
                identifier: 0x0001_0000,
            }
            .request()
            .unwrap(),
        })
        .await
        .unwrap()
    else {
        panic!("read")
    };
    assert_eq!(
        Dlt645Reading::from_value(&result.value).unwrap().value,
        Some(2.75)
    );
    backend
        .request(BackendCommand::Disconnect { session_id })
        .await
        .unwrap();
    backend
        .request(BackendCommand::StopSimulator {
            simulator_id: simulator.id,
        })
        .await
        .unwrap();
    let _released = tokio::net::TcpListener::bind(simulator.endpoint.authority())
        .await
        .unwrap();
    backend.shutdown().await.unwrap();
}
