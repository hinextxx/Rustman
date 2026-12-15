use rustman_iot_api::{DataValue, SimulatorDataPoint, SimulatorPointAccess};
use rustman_protocol_opcua::{OpcUaSimulator, OpcUaSimulatorConfig};

#[tokio::test]
async fn simulation_quality_counters_are_point_local_and_native_readback_is_not_an_ack() {
    let points = ["a", "b"].map(|id| {
        let mut point = SimulatorDataPoint::new(
            id,
            "",
            id,
            id,
            "uint16",
            DataValue::Unsigned(1),
            SimulatorPointAccess::ReadOnly,
        );
        point
            .options
            .insert("bad_every".into(), DataValue::Unsigned(2));
        point
    });
    let service = OpcUaSimulator::start(OpcUaSimulatorConfig {
        points: points.to_vec(),
        ..Default::default()
    })
    .await
    .unwrap();
    let target = service.simulation_target();
    target.validate(&points).unwrap();
    target
        .apply(&points[0], DataValue::Unsigned(2))
        .await
        .unwrap();
    target
        .apply(&points[1], DataValue::Unsigned(3))
        .await
        .unwrap();
    for point in &points {
        let observed = target.read(point).await.unwrap().unwrap();
        let native = observed.native.unwrap();
        assert_eq!(
            native.quality,
            Some(format!("{:?}", opcua::types::StatusCode::Good))
        );
        assert!(native.source_unix_ms.is_some());
        assert!(native.server_unix_ms.is_some());
    }
    target
        .apply(&points[0], DataValue::Unsigned(4))
        .await
        .unwrap();
    let observed = target.read(&points[0]).await.unwrap().unwrap();
    assert_eq!(observed.value, DataValue::Unsigned(4));
    assert_eq!(
        observed.native.unwrap().quality,
        Some(format!(
            "{:?}",
            opcua::types::StatusCode::BadNoCommunication
        ))
    );
    let mut invalid = points[0].clone();
    invalid
        .options
        .insert("bad_every".into(), DataValue::Text("invalid".into()));
    assert!(target.validate(&[invalid]).is_err());
    service.shutdown().await.unwrap();
}
