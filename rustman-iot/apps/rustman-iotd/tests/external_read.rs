//! Opt-in, read-only checks against a separately provisioned peer. No simulator is started.
use rustman_iot_api::{
    BackendCommand, BackendResult, ConnectionOptions, DataValue, Endpoint, OperationKind,
    OperationRequest, ProtocolId,
};
use rustman_iot_client::ChildBackendClient;
use std::{collections::BTreeMap, time::Duration};

async fn read_peer(protocol: ProtocolId, variable: &str, target: &str) -> DataValue {
    let address: std::net::SocketAddr = std::env::var(variable)
        .expect("Explicit peer address is required")
        .parse()
        .expect("Use IP:port");
    // Keep the opt-in entry point limited to a locally provisioned test peer.
    assert!(address.ip().is_loopback(), "Use a loopback test endpoint");
    let mut client = ChildBackendClient::spawn(env!("CARGO_BIN_EXE_rustman-iotd")).unwrap();
    let result = async {
        let connected = client
            .request(BackendCommand::Connect {
                protocol,
                options: ConnectionOptions::new(
                    Endpoint::new(address.ip().to_string(), address.port()),
                    Duration::from_secs(3),
                ),
            })
            .await?;
        let BackendResult::Connected { session_id } = connected else {
            panic!("Unexpected connection result");
        };
        let read = client
            .request(BackendCommand::Execute {
                session_id: session_id.clone(),
                request: OperationRequest {
                    operation: OperationKind::Read,
                    target: target.into(),
                    quantity: Some(1),
                    value: None,
                    options: BTreeMap::new(),
                },
            })
            .await;
        client
            .request(BackendCommand::Disconnect { session_id })
            .await?;
        read
    }
    .await;
    client
        .shutdown()
        .await
        .expect("Peer client must stop cleanly");
    let BackendResult::Operation(value) = result.expect("Read from provisioned peer") else {
        panic!("Unexpected read result");
    };
    value.value
}

#[tokio::test]
#[ignore = "Requires RUSTMAN_EXTERNAL_MODBUS_ADDR and a provisioned holding:100 register"]
async fn external_modbus_read_only() {
    let value = read_peer(
        ProtocolId::ModbusTcp,
        "RUSTMAN_EXTERNAL_MODBUS_ADDR",
        "holding:100",
    )
    .await;
    let expected: u64 = std::env::var("RUSTMAN_EXTERNAL_MODBUS_VALUE")
        .expect("Expected register value is required")
        .parse()
        .unwrap();
    assert_eq!(value, DataValue::List(vec![DataValue::Unsigned(expected)]));
}

#[tokio::test]
#[ignore = "Requires RUSTMAN_EXTERNAL_OPCUA_ADDR with a Security None endpoint"]
async fn external_opcua_read_only() {
    let value = read_peer(ProtocolId::OpcUa, "RUSTMAN_EXTERNAL_OPCUA_ADDR", "i=2258").await;
    assert_ne!(
        value,
        DataValue::Null,
        "Server CurrentTime must have a value"
    );
}
