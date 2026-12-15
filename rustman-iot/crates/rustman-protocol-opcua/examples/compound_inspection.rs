//! Default-dev upstream-type and real loopback qualification; no external device claim.
use opcua::types::{
    Array, ByteString, ExtensionObject, LocalizedText, Variant, VariantScalarTypeId,
};
use rustman_iot_api::{
    ConnectionOptions, DataValue, Endpoint, OperationKind, OperationRequest, SimulatorDataPoint,
    SimulatorPointAccess,
};
use rustman_iot_runtime::ProtocolConnector;
use rustman_protocol_opcua::{
    inspection::inspect, OpcUaConnector, OpcUaSimulator, OpcUaSimulatorConfig,
};
use std::{collections::BTreeMap, time::Duration};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let matrix = inspect(Variant::Array(Box::new(Array {
        value_type: VariantScalarTypeId::UInt64,
        values: vec![Variant::UInt64(u64::MAX), Variant::UInt64(0)],
        dimensions: Some(vec![1, 2]),
    })));
    assert_eq!(matrix.dimensions, [1, 2]);
    assert_eq!(
        matrix.value,
        DataValue::List(vec![DataValue::Unsigned(u64::MAX), DataValue::Unsigned(0)])
    );
    assert!(!matrix.limited && !matrix.unsupported);
    let bytes = vec![0, 255, 128, 13, 10];
    assert_eq!(
        inspect(Variant::ByteString(ByteString::from(bytes.clone()))).value,
        DataValue::Bytes(bytes.clone())
    );
    let text = inspect(Variant::LocalizedText(Box::new(LocalizedText {
        locale: "en-US".into(),
        text: "Exact text".into(),
    })));
    assert!(
        matches!(text.value, DataValue::Object(v) if v["text"] == DataValue::Text("Exact text".into()))
    );
    assert!(inspect(Variant::ExtensionObject(ExtensionObject::null())).unsupported);
    assert!(inspect(Variant::String("x".repeat(65_536).into())).limited);
    let nested = (0..18).fold(Variant::UInt64(1), |v, _| Variant::Variant(Box::new(v)));
    assert!(inspect(nested).limited);
    let large = Variant::Array(Box::new(Array::new(
        VariantScalarTypeId::UInt64,
        vec![Variant::UInt64(1); 1025],
    )?));
    assert!(inspect(large).limited);

    tokio::time::timeout(Duration::from_secs(30), async {
        let server = OpcUaSimulator::start(OpcUaSimulatorConfig {
            points: vec![SimulatorDataPoint::new(
                "bytes",
                "server",
                "Bytes",
                "bytes",
                "bytes",
                DataValue::Bytes(bytes.clone()),
                SimulatorPointAccess::ReadOnly,
            )],
            ..Default::default()
        })
        .await?;
        let address = server.address();
        let mut client = OpcUaConnector
            .connect(ConnectionOptions::new(
                Endpoint::new(address.ip().to_string(), address.port()),
                Duration::from_secs(5),
            ))
            .await?;
        let node = format!("ns={};s=bytes", server.namespace_index());
        let response = client
            .execute(OperationRequest {
                operation: OperationKind::Read,
                target: node.clone(),
                quantity: None,
                value: None,
                options: BTreeMap::from([(
                    "nodes".into(),
                    DataValue::List(vec![DataValue::Text(node)]),
                )]),
            })
            .await?;
        let DataValue::List(rows) = response.value else {
            panic!("missing sample rows")
        };
        let DataValue::Object(sample) = &rows[0] else {
            panic!("missing typed sample")
        };
        assert_eq!(sample["value"], DataValue::Bytes(bytes));
        assert_eq!(sample["good"], DataValue::Boolean(true));
        assert_eq!(sample["unsupported"], DataValue::Boolean(false));
        assert_eq!(sample["truncated"], DataValue::Boolean(false));
        assert!(sample.contains_key("source_timestamp") && sample.contains_key("server_timestamp"));
        client.disconnect().await?;
        server.shutdown().await?;
        let _rebound = tokio::net::TcpListener::bind(address).await?;
        Ok::<_, Box<dyn std::error::Error>>(())
    })
    .await??;
    println!("PASS bounded upstream compound types, exact uint64/bytes, limits, unknown bodies and real OPC UA sample metadata; no writes");
    Ok(())
}
