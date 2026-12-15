//! Finite dictionary qualification; synthetic values are not meter certification.
use dlt645_2007::{ApplicationBody, ApplicationLayer, Direction, FunctionCode};
use rustman_iot_api::{
    DataValue, ProtocolId, SerialSettings, SimulatorDataPoint, SimulatorPointAccess,
    SimulatorProfile,
    dlt645::{Dlt645Connection, Dlt645Read, Dlt645Reading, Dlt645Transport},
};
use rustman_iot_runtime::{ProtocolConnector, ProtocolSession};
use rustman_protocol_dlt645::{Dlt645Connector, Dlt645Simulator};
use std::fmt::Write as _;
use std::{path::PathBuf, time::Duration};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

const SAMPLES: &[(u32, &[u8], f64, &str)] = &[
    (0x0001_0000, &[0x75, 0x02, 0, 0], 2.75, "kWh"),
    (0x0002_0000, &[0x75, 0x02, 0, 0], 2.75, "kWh"),
    (0x0201_0100, &[0x01, 0x23], 230.1, "V"),
    (0x0201_0200, &[0x02, 0x23], 230.2, "V"),
    (0x0201_0300, &[0x99, 0x22], 229.9, "V"),
    (0x0280_0002, &[0x01, 0x50], 50.01, "Hz"),
];

#[tokio::main]
async fn main() -> Result<()> {
    tokio::time::timeout(Duration::from_secs(30), qualify()).await?
}

async fn qualify() -> Result<()> {
    let root = PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?);
    if !root.starts_with(std::path::PathBuf::from(std::env::var("RUSTMAN_WORK_DIR")?).canonicalize()?) {
        return Err("Volume-scoped acceptance root required".into());
    }
    let directory = root.join(format!("dlt645-numeric-identifiers-{}", std::process::id()));
    std::fs::create_dir(&directory)?;
    let mut evidence =
        String::from("Synthetic public-API dictionary probes; no external meter claim.\n");
    for &(identifier, raw, expected, unit) in SAMPLES {
        proto_common::bcd::decode(raw)?;
        let mut payload = identifier.to_le_bytes().to_vec();
        payload.extend(raw);
        let app = ApplicationLayer::decode(
            &payload,
            FunctionCode::ReadData,
            Direction::SlaveToMaster,
            false,
            "dlt645-2007",
            "",
        )?;
        let ApplicationBody::ReadResponse { items } = app.body else {
            return Err("Missing decoded response".into());
        };
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].identifier.to_u32(), identifier);
        let value = items[0]
            .parsed_value
            .as_ref()
            .and_then(dlt645_2007::FieldValue::as_float)
            .ok_or("Dictionary did not return a scalar float")?;
        assert!((value - expected).abs() < 1e-8, "{identifier:08X}: {value}");
        writeln!(evidence, "{identifier:08X} {raw:02X?} -> {value} {unit}: {:?}",
            items[0].parsed_value)?;
    }
    for serial in [false, true] {
        adapter_workflow(serial, &mut evidence).await?;
    }
    std::fs::write(directory.join("result.txt"), evidence)?;
    println!("PASS: {}", directory.display());
    Ok(())
}

async fn observe(
    client: &mut dyn ProtocolSession,
    meter: &str,
    identifier: u32,
) -> Result<Dlt645Reading> {
    let reply = client
        .execute(
            Dlt645Read {
                meter: meter.into(),
                identifier,
            }
            .request()?,
        )
        .await?;
    Ok(Dlt645Reading::from_value(&reply.value)?)
}

#[allow(clippy::too_many_lines)] // Keep setup, protocol assertions and teardown in one fixture.
async fn adapter_workflow(serial: bool, evidence: &mut String) -> Result<()> {
    let mut profile = SimulatorProfile::new(ProtocolId::Dlt645, "127.0.0.1:0");
    for &(identifier, raw, _, _) in SAMPLES {
        profile.points.push(SimulatorDataPoint::new(
            format!("numeric-{identifier}"),
            "",
            "Numeric fixture",
            format!("000000000011:{identifier:08X}"),
            "bytes",
            DataValue::Bytes(raw.to_vec()),
            SimulatorPointAccess::ReadOnly,
        ));
    }
    for (meter, identifier, raw) in [
        (12, 0x0201_0100, vec![0xfa, 0x23]),
        (13, 0x0201_0100, vec![0x01]),
        (14, 0x0280_0002, vec![0x01, 0x50, 0x00]),
        (15, 0x0280_0002, vec![0x99, 0x99]),
        (16, 0x0201_0100, vec![0x99, 0x99]),
        (17, 0x0201_0100, vec![0x00, 0x00]),
        // Signed current remains raw: no unsigned-decimal interpretation is admitted.
        (18, 0x0202_0100, vec![0x34, 0x12, 0x80]),
    ] {
        profile.points.push(SimulatorDataPoint::new(
            format!("fixture-{meter}"),
            "",
            "Boundary fixture",
            format!("{meter:012}:{identifier:08X}"),
            "bytes",
            DataValue::Bytes(raw),
            SimulatorPointAccess::ReadOnly,
        ));
    }
    let pair = serial.then(rustman_serial::test_support::SocatPair::spawn);
    let serial_settings = |device: &std::path::Path| SerialSettings {
        device: device.to_string_lossy().into_owned(),
        baud_rate: 2400,
        parity: rustman_iot_api::SerialParity::None,
        stop_bits: 1,
        virtual_port: true,
    };
    if let Some(pair) = &pair {
        profile.options.insert(
            "serial_settings".into(),
            DataValue::Text(serde_json::to_string(&serial_settings(&pair.b))?),
        );
    }
    let server = Dlt645Simulator::start(profile).await?;
    let endpoint = server.endpoint();
    let config = Dlt645Connection {
        transport: pair.as_ref().map_or_else(
            || Dlt645Transport::Tcp {
                host: endpoint.host.clone(),
                port: endpoint.port,
            },
            |pair| Dlt645Transport::Serial {
                settings: serial_settings(&pair.a),
            },
        ),
        timeout_ms: 1000,
    };
    let mut client = Dlt645Connector.connect(config.options()?).await?;
    for &(identifier, raw, expected, unit) in SAMPLES {
        let reading = observe(&mut *client, "000000000011", identifier).await?;
        assert_eq!(reading.raw, raw);
        assert!(
            reading
                .value
                .is_some_and(|value| (value - expected).abs() < 1e-8)
        );
        assert_eq!(reading.unit.as_deref(), Some(unit));
        assert!(reading.received_unix_ms > 0);
    }
    for (meter, identifier, expected) in [
        (15, 0x0280_0002, 99.99),
        (16, 0x0201_0100, 999.9),
        (17, 0x0201_0100, 0.0),
    ] {
        assert!(
            observe(&mut *client, &format!("{meter:012}"), identifier)
                .await?
                .value
                .is_some_and(|value| (value - expected).abs() < 1e-8)
        );
    }
    let raw = observe(&mut *client, "000000000018", 0x0202_0100).await?;
    assert_eq!(raw.raw, [0x34, 0x12, 0x80]);
    assert!(raw.value.is_none() && raw.unit.is_none());
    client.disconnect().await?;
    if !serial {
        for (meter, identifier) in [(12, 0x0201_0100), (13, 0x0201_0100), (14, 0x0280_0002)] {
            let mut client = Dlt645Connector.connect(config.options()?).await?;
            assert!(
                observe(&mut *client, &format!("{meter:012}"), identifier)
                    .await
                    .is_err()
            );
            assert!(
                observe(&mut *client, "000000000011", 0x0201_0100)
                    .await
                    .unwrap_err()
                    .to_string()
                    .contains("Session closed")
            );
            client.disconnect().await?;
        }
        let mut reconnected = Dlt645Connector.connect(config.options()?).await?;
        assert!(
            observe(&mut *reconnected, "000000000011", 0x0201_0100)
                .await?
                .value
                .is_some()
        );
        reconnected.disconnect().await?;
    }
    server.shutdown().await?;
    if let Some(pair) = &pair {
        drop(rustman_serial::open(&pair.config(true))?);
        drop(rustman_serial::open(&pair.config(false))?);
    } else {
        drop(tokio::net::TcpListener::bind((endpoint.host.as_str(), endpoint.port)).await?);
    }
    drop(pair);
    writeln!(evidence, "PASS serial={serial}: energy, phase voltage, frequency, zero/max boundaries, raw unsupported current, explicit close and port release. TCP additionally rejects invalid BCD/width and requires manual reconnect.")?;
    Ok(())
}
