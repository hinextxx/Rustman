//! Real TCP and socat RTU acquisition through application planning and the owned adapter.
use rustman_iot_api::{
    DataValue, ProtocolId, SerialSettings, SimulatorDataPoint, SimulatorDevice,
    SimulatorPointAccess,
};
use rustman_iot_application::{
    Point, PointList, PointPoller, plan_reads, preview_engineering_write, preview_point_write,
    read_plan_message, MAX_POINTS,
};
use rustman_iot_runtime::{ProtocolSession, RuntimeError};
use rustman_protocol_modbus::{
    ModbusClient, ModbusRtuSimulator, ModbusSimulator, ModbusSimulatorConfig,
};
use rustman_serial::{open, test_support::SocatPair};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

fn config() -> ModbusSimulatorConfig {
    let point = |id, unit, target, ty, value| {
        SimulatorDataPoint::new(
            id,
            unit,
            id,
            target,
            ty,
            DataValue::Unsigned(value),
            SimulatorPointAccess::ReadWrite,
        )
    };
    ModbusSimulatorConfig {
        memory_size: 16,
        devices: vec![
            SimulatorDevice::new("1", "First"),
            SimulatorDevice::new("2", "Second"),
        ],
        points: vec![
            point("wide", "1", "holding:0", "uint32", 0x1234_5678),
            point("scaled", "1", "holding:2", "uint16", 42),
            point("edge", "1", "holding:15", "uint16", 7),
            point("other", "2", "holding:0", "uint16", 99),
        ],
        ..Default::default()
    }
}
fn list(protocol: ProtocolId) -> PointList {
    let point = |id: &str, target: &str| Point {
        id: id.into(),
        name: id.into(),
        target: target.into(),
        ..Default::default()
    };
    PointList {
        id: "acquisition".into(),
        name: "Mixed units and outcomes".into(),
        protocol,
        interval_ms: 100,
        points: vec![
            Point {
                data_type: "uint32".into(),
                ..point("wide", "holding:0")
            },
            Point {
                scale: "0.5".into(),
                offset: "1".into(),
                ..point("scaled", "holding:2")
            },
            point("edge", "holding:15"),
            point("missing", "holding:16"),
            Point {
                unit: 2,
                ..point("other", "holding:0")
            },
            Point {
                data_type: "uint32".into(),
                ..point("invalid", "holding:65535")
            },
            Point {
                data_type: "uint32".into(),
                byte_swap: true,
                word_order: "little".into(),
                ..point("swapped", "holding:0")
            },
            Point {
                enabled: false,
                ..point("disabled", "holding:4")
            },
        ],
    }
}
async fn exercise(client: &mut ModbusClient) -> Result<()> {
    let list = list(client.protocol());
    let plan = plan_reads(&list);
    assert_eq!(plan.len(), 5);
    assert_eq!(plan[0].request.as_ref().unwrap().quantity, Some(3));
    assert_eq!(plan[1].request.as_ref().unwrap().quantity, Some(2));
    let summary = read_plan_message(&list);
    assert!(summary.contains("7 enabled points in 4 initial exchanges across 2 units; 1 invalid"));
    let mut poller = PointPoller::new(list.clone(), false, Instant::now())?;
    let mut sent = 0;
    while !poller.finished {
        let batch = poller
            .next(Instant::now())
            .ok_or("Missing scheduled exchange")?;
        let mut fatal = false;
        let result = match &batch.request {
            Ok(request) => {
                sent += 1;
                let result = client.execute(request.clone()).await;
                fatal = matches!(
                    result,
                    Err(RuntimeError::Connection(_)
                        | RuntimeError::TransientConnection(_)
                        | RuntimeError::Timeout)
                );
                result
                    .map(|response| response.value)
                    .map_err(|error| error.to_string())
            }
            Err(error) => Err(error.clone()),
        };
        poller.complete(batch, &result, fatal, Instant::now());
    }
    assert_eq!(sent, 6, "One failed grouped range adds two single reads");
    assert_eq!(poller.samples.len(), 7);
    for (id, expected) in [
        ("wide", DataValue::Unsigned(0x1234_5678)),
        ("scaled", DataValue::Float(22.0)),
        ("edge", DataValue::Unsigned(7)),
        ("other", DataValue::Unsigned(99)),
        ("swapped", DataValue::Unsigned(0x7856_3412)),
    ] {
        let sample = &poller.samples[id];
        assert_eq!(sample.decoded, Some(DataValue::List(vec![expected])));
        assert!(sample.error.is_none() && sample.received_ms > 0);
    }
    for id in ["missing", "invalid"] {
        let sample = &poller.samples[id];
        assert!(sample.raw.is_none() && sample.decoded.is_none() && sample.error.is_some());
        assert_eq!(sample.received_ms, 0);
    }
    assert_eq!(
        poller.samples["scaled"].raw,
        Some(DataValue::List(vec![DataValue::Unsigned(42)]))
    );
    assert!(
        preview_engineering_write(&list.points[1], &list.protocol, "26", true).is_err(),
        "No unqualified inverse scaling"
    );
    let preview = preview_engineering_write(&list.points[0], &list.protocol, "16909060", true)?;
    assert_eq!(
        preview.write.value,
        Some(DataValue::List(vec![
            DataValue::Unsigned(0x0102),
            DataValue::Unsigned(0x0304)
        ]))
    );
    let acknowledged = client.execute(preview.write).await?.value;
    let readback = client
        .execute(preview.read_back.ok_or("Expected explicit read-back")?)
        .await?
        .value;
    assert_eq!(readback, acknowledged);
    let raw = preview_point_write(&list.points[1], &list.protocol, "[50]", true)?;
    client.execute(raw.write).await?;
    let readback = client.execute(raw.read_back.unwrap()).await?.value;
    assert_eq!(
        list.points[1].decode(&list.protocol, &readback)?,
        DataValue::List(vec![DataValue::Float(26.0)])
    );
    let other = client
        .execute(list.points[4].read_request(&list.protocol)?)
        .await?
        .value;
    assert_eq!(other, DataValue::List(vec![DataValue::Unsigned(99)]));
    Ok(())
}

async fn measure_full_list(client: &mut ModbusClient) -> Result<Vec<u64>> {
    let list = PointList {
        id: "maximum-capacity".into(),
        name: "Maximum-capacity acquisition".into(),
        protocol: client.protocol(),
        interval_ms: 100,
        points: (0..MAX_POINTS).map(|index| Point {
            id: format!("point-{index}"),
            name: format!("Register {index}"),
            target: format!("holding:{index}"),
            ..Default::default()
        }).collect(),
    };
    assert_eq!(plan_reads(&list).len(), MAX_POINTS.div_ceil(125));
    let mut samples = Vec::with_capacity(30);
    // Include planning, actual protocol exchanges and decoding; exclude the warmup.
    for iteration in 0..=30 {
        let start = Instant::now();
        let mut poller = PointPoller::new(list.clone(), false, start)?;
        let mut exchanges = 0;
        while !poller.finished {
            let batch = poller.next(Instant::now()).ok_or("Missing full-list exchange")?;
            let response = client.execute(batch.request.clone()?).await?.value;
            poller.complete(batch, &Ok(response), false, Instant::now());
            exchanges += 1;
        }
        let elapsed = u64::try_from(start.elapsed().as_micros())?;
        assert_eq!(exchanges, MAX_POINTS.div_ceil(125));
        assert_eq!(poller.samples.len(), MAX_POINTS);
        for (index, point) in list.points.iter().enumerate() {
            let sample = &poller.samples[&point.id];
            assert_eq!(sample.decoded, Some(DataValue::List(vec![DataValue::Unsigned(index as u64)])));
            assert!(sample.error.is_none() && sample.received_ms > 0);
        }
        if iteration != 0 { samples.push(elapsed); }
    }
    Ok(samples)
}

async fn full_capacity(directory: &Path) -> Result<()> {
    let config = ModbusSimulatorConfig {
        memory_size: MAX_POINTS,
        devices: vec![SimulatorDevice::new("1", "Capacity fixture")],
        points: (0..MAX_POINTS).map(|index| SimulatorDataPoint::new(
            format!("point-{index}"), "1", format!("Register {index}"),
            format!("holding:{index}"), "uint16", DataValue::Unsigned(index as u64),
            SimulatorPointAccess::ReadOnly,
        )).collect(),
        ..Default::default()
    };
    let tcp = ModbusSimulator::start(config.clone()).await?;
    let address = tcp.address();
    let mut client = ModbusClient::connect(address, 1, Duration::from_secs(2)).await?;
    let tcp_samples = measure_full_list(&mut client).await?;
    client.disconnect().await?;
    tcp.shutdown().await?;
    drop(tokio::net::TcpListener::bind(address).await?);

    let pair = SocatPair::spawn();
    let settings = SerialSettings::from_options(&BTreeMap::from([
        ("device".into(), pair.config(true).device),
        ("parity".into(), "None".into()),
        ("virtual_port".into(), "true".into()),
    ]))?;
    let rtu = ModbusRtuSimulator::start(settings, config).await?;
    let mut client = ModbusClient::attach_rtu(open(&pair.config(false))?, 1, Duration::from_secs(2));
    let rtu_samples = measure_full_list(&mut client).await?;
    client.disconnect().await?;
    drop(client);
    rtu.shutdown().await?;
    drop(open(&pair.config(false))?);
    drop(open(&pair.config(true))?);
    drop(pair);
    std::fs::write(directory.join("capacity.log"), format!(
        "points={MAX_POINTS} measured_cycles=30 exchanges_per_cycle={}\nRUSTMAN_PERF {{\"workload\":\"modbus_tcp_full_list\",\"unit\":\"us\",\"samples\":{tcp_samples:?}}}\nRUSTMAN_PERF {{\"workload\":\"modbus_rtu_full_list\",\"unit\":\"us\",\"samples\":{rtu_samples:?}}}\nInternal loopback and socat PTY only, not hardware baud-rate or native rendering evidence.\n",
        MAX_POINTS.div_ceil(125),
    ))?;
    Ok(())
}
#[tokio::main]
async fn main() -> Result<()> {
    tokio::time::timeout(Duration::from_secs(45), qualify()).await?
}
async fn qualify() -> Result<()> {
    let root = PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?);
    if !root.starts_with(std::path::PathBuf::from(std::env::var("RUSTMAN_WORK_DIR")?).canonicalize()?) {
        return Err("Isolated volume root required".into());
    }
    let directory = root.join(format!("modbus-point-acquisition-{}", std::process::id()));
    std::fs::create_dir(&directory)?;
    let tcp = ModbusSimulator::start(config()).await?;
    let address = tcp.address();
    let mut client = ModbusClient::connect(address, 1, Duration::from_secs(2)).await?;
    exercise(&mut client).await?;
    client.disconnect().await?;
    tcp.shutdown().await?;
    drop(tokio::net::TcpListener::bind(address).await?);
    let pair = SocatPair::spawn();
    let settings = SerialSettings::from_options(&BTreeMap::from([
        ("device".into(), pair.config(true).device),
        ("parity".into(), "None".into()),
        ("virtual_port".into(), "true".into()),
    ]))?;
    let rtu = ModbusRtuSimulator::start(settings, config()).await?;
    let mut client =
        ModbusClient::attach_rtu(open(&pair.config(false))?, 1, Duration::from_secs(2));
    exercise(&mut client).await?;
    client.disconnect().await?;
    drop(client);
    rtu.shutdown().await?;
    drop(open(&pair.config(false))?);
    drop(open(&pair.config(true))?);
    drop(pair);
    full_capacity(&directory).await?;
    std::fs::write(
        directory.join("result.txt"),
        "PASS: TCP/socat RTU multi-unit contiguous planning, disabled/invalid barriers, device exception split and per-point outcomes, retained raw versus scaled/byte-word decoded values, explicit typed/raw write and readback, no inverse scale or write replay, unit isolation, port/device release; internal loopback only\n",
    )?;
    println!("PASS: Modbus point acquisition {}", directory.display());
    Ok(())
}
