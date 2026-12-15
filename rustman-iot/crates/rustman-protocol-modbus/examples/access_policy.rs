//! Real TCP and socat RTU qualification through unchanged tokio-modbus APIs.
use rustman_iot_api::{
    DataValue, SerialSettings, SimulatorDataPoint, SimulatorDevice, SimulatorPointAccess,
};
use rustman_protocol_modbus::{ModbusRtuSimulator, ModbusSimulator, ModbusSimulatorConfig};
use rustman_serial::{open, test_support::SocatPair};
use std::{collections::BTreeMap, path::PathBuf, time::Duration};
use tokio_modbus::{
    client::{self, Client, Context, Reader, Writer},
    prelude::SlaveContext,
    ExceptionCode, Slave,
};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

fn config() -> ModbusSimulatorConfig {
    let point = |id, unit, target, ty, value, access| {
        SimulatorDataPoint::new(id, unit, id, target, ty, value, access)
    };
    let mut disabled = point(
        "disabled",
        "1",
        "holding:8",
        "uint16",
        DataValue::Unsigned(0),
        SimulatorPointAccess::ReadOnly,
    );
    disabled.enabled = false;
    ModbusSimulatorConfig {
        devices: vec![
            SimulatorDevice::new("1", "Unit 1"),
            SimulatorDevice::new("2", "Unit 2"),
        ],
        points: vec![
            point(
                "word",
                "1",
                "holding:2",
                "uint32",
                DataValue::Unsigned(0x1234_5678),
                SimulatorPointAccess::ReadOnly,
            ),
            point(
                "coil",
                "1",
                "coil:2",
                "bool",
                DataValue::Boolean(true),
                SimulatorPointAccess::ReadOnly,
            ),
            point(
                "last",
                "1",
                "holding:65535",
                "uint16",
                DataValue::Unsigned(7),
                SimulatorPointAccess::ReadOnly,
            ),
            point(
                "other",
                "2",
                "holding:2",
                "uint16",
                DataValue::Unsigned(9),
                SimulatorPointAccess::ReadWrite,
            ),
            disabled,
        ],
        ..Default::default()
    }
}

async fn qualify(client: &mut Context) -> Result<()> {
    let denied = Err(ExceptionCode::IllegalDataAddress);
    client.set_slave(Slave(1));
    let seed = client.read_holding_registers(0, 6).await??;
    assert_eq!(client.write_single_register(2, 44).await?, denied);
    assert_eq!(client.write_single_register(3, 44).await?, denied);
    assert_eq!(
        client
            .write_multiple_registers(1, &[11, 22, 33, 44])
            .await?,
        denied
    );
    assert_eq!(client.read_holding_registers(0, 6).await??, seed);
    assert_eq!(client.write_single_register(65535, 44).await?, denied);
    assert_eq!(client.read_holding_registers(65535, 1).await??, vec![7]);
    assert_eq!(client.write_single_coil(2, false).await?, denied);
    assert_eq!(
        client.write_multiple_coils(1, &[true, false, true]).await?,
        denied
    );
    assert_eq!(client.read_coils(1, 3).await??, vec![false, true, false]);
    client.write_single_register(0, 10).await??;
    client.write_multiple_registers(4, &[40, 50]).await??;
    assert_eq!(client.read_holding_registers(4, 2).await??, vec![40, 50]);
    client.write_multiple_registers(8, &[80, 90]).await??;
    assert_eq!(client.read_holding_registers(8, 2).await??, vec![80, 90]);
    client.write_single_coil(0, true).await??;
    client.write_multiple_coils(3, &[true, false]).await??;
    assert_eq!(client.read_coils(3, 2).await??, vec![true, false]);
    // Unsupported write functions must not bypass the supported-function policy.
    assert_eq!(
        client.masked_write_register(2, 0, 1).await?,
        Err(ExceptionCode::IllegalFunction)
    );
    assert_eq!(
        client.read_write_multiple_registers(2, 1, 2, &[1]).await?,
        Err(ExceptionCode::IllegalFunction)
    );
    client.set_slave(Slave(2));
    client.write_single_register(2, 99).await??;
    client.write_single_coil(2, true).await??;
    assert_eq!(client.read_holding_registers(2, 1).await??, vec![99]);
    client.set_slave(Slave(1));
    assert_eq!(client.read_holding_registers(2, 2).await??, seed[2..4]);
    Ok(())
}

async fn tcp() -> Result<()> {
    let config = config();
    let server = ModbusSimulator::start(config.clone()).await?;
    let address = server.address();
    let mut client = client::tcp::connect_slave(address, Slave(1)).await?;
    let result = tokio::time::timeout(Duration::from_secs(10), qualify(&mut client)).await;
    if matches!(result, Ok(Ok(()))) {
        let target = server.simulation_target(&config.devices)?;
        target
            .apply(&config.points[0], DataValue::Unsigned(77))
            .await
            .map_err(|e| format!("Local update: {e:?}"))?;
        assert_eq!(client.read_holding_registers(2, 2).await??, vec![0, 77]);
        assert_eq!(
            client.write_single_register(3, 66).await?,
            Err(ExceptionCode::IllegalDataAddress)
        );
    }
    client.disconnect().await?;
    server.shutdown().await?;
    drop(tokio::net::TcpListener::bind(address).await?);
    result??;
    Ok(())
}

async fn rtu() -> Result<()> {
    let pair = SocatPair::spawn();
    let config = config();
    let settings = SerialSettings::from_options(&BTreeMap::from([
        ("device".into(), pair.config(true).device),
        ("parity".into(), "None".into()),
        ("virtual_port".into(), "true".into()),
    ]))?;
    let server = ModbusRtuSimulator::start(settings, config.clone()).await?;
    let mut client = client::rtu::attach_slave(open(&pair.config(false))?, Slave(1));
    let result = tokio::time::timeout(Duration::from_secs(15), qualify(&mut client)).await;
    if matches!(result, Ok(Ok(()))) {
        let target = server.simulation_target(&config.devices)?;
        target
            .apply(&config.points[0], DataValue::Unsigned(88))
            .await
            .map_err(|e| format!("Local update: {e:?}"))?;
        assert_eq!(client.read_holding_registers(2, 2).await??, vec![0, 88]);
        assert_eq!(
            client.write_single_register(2, 66).await?,
            Err(ExceptionCode::IllegalDataAddress)
        );
    }
    client.disconnect().await?;
    drop(client);
    server.shutdown().await?;
    drop(open(&pair.config(false))?);
    drop(open(&pair.config(true))?);
    result??;
    Ok(())
}

#[tokio::main]
async fn main() -> Result<()> {
    let root = PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?).join("modbus-access");
    std::fs::create_dir_all(&root)?;
    let mut overlap = config();
    overlap.points.push(SimulatorDataPoint::new(
        "overlap",
        "1",
        "Overlap",
        "holding:3",
        "uint16",
        DataValue::Unsigned(0),
        SimulatorPointAccess::ReadWrite,
    ));
    assert!(ModbusSimulator::start(overlap).await.is_err());
    let mut duplicate = config();
    let mut alias = SimulatorDevice::new("alias", "Alias");
    alias
        .options
        .insert("unit_id".into(), DataValue::Unsigned(1));
    duplicate.devices.push(alias);
    assert!(ModbusSimulator::start(duplicate).await.is_err());
    tcp().await?;
    rtu().await?;
    let evidence = "PASS: TCP and socat RTU single/range protection, full typed spans, no partial writes, unit isolation, writable and unconfigured addresses, disabled points, unsupported functions, local generation, profile rejection and resource release. Internal loopback only.\n";
    std::fs::write(root.join(format!("{}.txt", std::process::id())), evidence)?;
    print!("{evidence}");
    Ok(())
}
