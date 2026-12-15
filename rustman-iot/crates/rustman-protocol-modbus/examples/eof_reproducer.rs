//! Manual loopback qualification of tokio-modbus 0.17 clean-close errors.
use std::time::Duration;

use rustman_iot_api::{OperationKind, OperationRequest};
use rustman_iot_runtime::{ProtocolSession, RuntimeError};
use rustman_protocol_modbus::{ModbusClient, ModbusSimulator, ModbusSimulatorConfig};
use tokio_modbus::client::Reader;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let service = ModbusSimulator::start(ModbusSimulatorConfig::default()).await?;
    let mut upstream = tokio_modbus::client::tcp::connect_slave(service.address(), tokio_modbus::Slave(1)).await?;
    let mut adapter = ModbusClient::connect(service.address(), 1, Duration::from_secs(1)).await?;
    let request = OperationRequest {
        operation: OperationKind::Read,
        target: "holding:100".into(),
        quantity: Some(1),
        value: None,
        options: std::collections::BTreeMap::new(),
    };
    upstream.read_holding_registers(100, 1).await??;
    adapter.execute(request.clone()).await?;
    service.shutdown().await?;
    let raw = tokio::time::timeout(Duration::from_secs(1), upstream.read_holding_registers(100, 1)).await?;
    println!("Upstream close result (errno may be stale): {raw:?}");
    let classified = adapter.execute(request).await;
    println!("Rustman public-stream observation: {classified:?}");
    adapter.disconnect().await?;
    if !matches!(classified, Err(RuntimeError::TransientConnection(_))) {
        return Err("Closed loopback transport was not classified as transient".into());
    }
    Ok(())
}
