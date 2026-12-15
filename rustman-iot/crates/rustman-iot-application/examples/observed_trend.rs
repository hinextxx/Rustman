//! Real value reads with bounded display retention and immutable capture inspection.
use rustman_iot_api::{
    DataValue, ProtocolId, SimulatorDataPoint, SimulatorDevice, SimulatorPointAccess,
};
use rustman_iot_application::{
    Point,
    acquisition::{AcquiredRow, CapturedValue, MAX_CAPTURE_BYTES, ValueCapture, ValueScope},
    trend::{MAX_TREND_SAMPLES, TrendHistory},
};
use rustman_iot_runtime::ProtocolSession;
use rustman_protocol_modbus::{ModbusClient, ModbusSimulator, ModbusSimulatorConfig};
use std::{
    path::PathBuf,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

#[tokio::main]
async fn main() -> Result<()> {
    tokio::time::timeout(Duration::from_secs(30), qualify()).await?
}
#[allow(clippy::too_many_lines)] // Keep setup, protocol assertions and teardown in one fixture.
async fn qualify() -> Result<()> {
    let root = PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?);
    if !root.starts_with(std::path::PathBuf::from(std::env::var("RUSTMAN_WORK_DIR")?).canonicalize()?) {
        return Err("Volume-scoped acceptance root required".into());
    }
    let directory = root.join(format!("observed-trend-{}", std::process::id()));
    std::fs::create_dir(&directory)?;
    let point = SimulatorDataPoint::new(
        "counter",
        "1",
        "Counter",
        "holding:0",
        "uint16",
        DataValue::Unsigned(4),
        SimulatorPointAccess::ReadWrite,
    );
    let wide = SimulatorDataPoint::new(
        "wide",
        "1",
        "Exact integer",
        "holding:4",
        "uint64",
        DataValue::Unsigned(u64::MAX),
        SimulatorPointAccess::ReadWrite,
    );
    let mut device = SimulatorDevice::new("1", "Observed device");
    device
        .options
        .insert("unit_id".into(), DataValue::Unsigned(1));
    let definition = ModbusSimulatorConfig {
        devices: vec![device],
        points: vec![point.clone(), wide.clone()],
        ..Default::default()
    };
    let server = ModbusSimulator::start(definition.clone()).await?;
    let target = server.simulation_target(&definition.devices)?;
    let address = server.address();
    let mut client = ModbusClient::connect(address, 1, Duration::from_secs(1)).await?;
    let read = Point {
        target: point.target.clone(),
        ..Default::default()
    }
    .read_request(&ProtocolId::ModbusTcp)?;
    let mut history = TrendHistory::default();
    let mut prior_receipt = 0;
    for value in 0..140_u64 {
        target
            .apply(&point, DataValue::Unsigned(value))
            .await
            .map_err(|error| format!("{error:?}"))?;
        let raw = client.execute(read.clone()).await?.value;
        assert_eq!(raw, DataValue::List(vec![DataValue::Unsigned(value)]));
        let receipt = next_receipt(prior_receipt).await?;
        prior_receipt = receipt;
        history.record(receipt, Some(&raw));
        history.record(receipt, Some(&raw));
    }
    assert_eq!(history.samples().len(), MAX_TREND_SAMPLES);
    assert_eq!(history.evicted_samples(), 12);
    client.disconnect().await?;
    history.break_segment("Explicit disconnect");
    history.break_segment("Explicit disconnect");
    assert_eq!(
        history.interruptions(),
        1,
        "Repeated empty refresh is not another interruption"
    );
    assert!(history.samples().is_empty());
    let mut client = ModbusClient::connect(address, 1, Duration::from_secs(1)).await?;
    let raw = client.execute(read).await?.value;
    let receipt = next_receipt(prior_receipt).await?;
    history.record(receipt, Some(&raw));
    assert_eq!(history.samples().len(), 1);
    assert!(history.gap_reason().is_none());
    assert_eq!(history.last_interruption(), Some("Explicit disconnect"));
    assert_eq!(history.evicted_samples(), 12);
    let wide_point = Point {
        target: wide.target.clone(),
        data_type: "uint64".into(),
        ..Default::default()
    };
    let wide_raw = client
        .execute(wide_point.read_request(&ProtocolId::ModbusTcp)?)
        .await?
        .value;
    let exact = wide_point.decode(&ProtocolId::ModbusTcp, &wide_raw)?;
    assert_eq!(exact, DataValue::List(vec![DataValue::Unsigned(u64::MAX)]));
    let receipt = next_receipt(receipt).await?;
    history.record(receipt, Some(&exact));
    assert!(
        history.samples().is_empty(),
        "Chart must not silently round a large integer"
    );
    assert_eq!(history.interruptions(), 2);
    let mut budget = MAX_CAPTURE_BYTES;
    let capture = ValueCapture::new(
        "modbus-tcp".into(),
        "Internal loopback inspection".into(),
        "point-list".into(),
        receipt.to_string(),
        vec![AcquiredRow {
            id: "wide".into(),
            name: "Exact integer".into(),
            target: wide.target.clone(),
            unit: Some(1),
            data_type: "uint64".into(),
            enabled: true,
            status: "Observed (non-atomic)".into(),
            value: Some(CapturedValue::capture(&exact, &mut budget)?),
            raw: Some(CapturedValue::capture(&wide_raw, &mut budget)?),
            received_unix_ms: Some(receipt.to_string()),
            source_timestamp: None,
            server_timestamp: None,
            selected: true,
            visible: false,
        }],
    )?
    .select(ValueScope::Selected)?;
    assert_eq!(capture.hidden_selected_count, 1);
    let json = serde_json::to_vec_pretty(&capture)?;
    assert!(String::from_utf8(json.clone())?.contains("18446744073709551615"));
    target
        .apply(&wide, DataValue::Unsigned(7))
        .await
        .map_err(|error| format!("{error:?}"))?;
    assert_eq!(
        serde_json::to_vec_pretty(&capture)?,
        json,
        "Frozen capture must not track later service changes"
    );
    std::fs::write(directory.join("capture.json"), json)?;
    assert_eq!(point.value, DataValue::Unsigned(4));
    assert_eq!(wide.value, DataValue::Unsigned(u64::MAX));
    client.disconnect().await?;
    server.shutdown().await?;
    let fresh = ModbusSimulator::start(definition).await?;
    let fresh_address = fresh.address();
    let mut client = ModbusClient::connect(fresh.address(), 1, Duration::from_secs(1)).await?;
    assert_eq!(
        client
            .execute(wide_point.read_request(&ProtocolId::ModbusTcp)?)
            .await?
            .value,
        wide_raw
    );
    client.disconnect().await?;
    fresh.shutdown().await?;
    drop(tokio::net::TcpListener::bind(address).await?);
    drop(tokio::net::TcpListener::bind(fresh_address).await?);
    std::fs::write(
        directory.join("result.txt"),
        "PASS: 140 real reads, 128 retained with 12 evictions; duplicate snapshots suppressed; disconnect gap retained after resume; no rounded uint64 chart; exact frozen JSON/hidden selected scope; runtime update leaves seeds unchanged; restart restores seeds and releases ports. Internal loopback only.\n",
    )?;
    println!("PASS: {}", directory.display());
    Ok(())
}

async fn next_receipt(previous: u128) -> Result<u128> {
    loop {
        let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis();
        if now > previous {
            return Ok(now);
        }
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
}
