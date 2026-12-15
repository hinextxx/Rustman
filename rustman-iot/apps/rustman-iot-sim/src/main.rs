use std::net::SocketAddr;
use std::num::NonZeroU64;
use std::path::PathBuf;

use clap::{Parser, Subcommand};
use rustman_iot_simulator::FaultProfile;
use rustman_protocol_bacnet::{BacnetIpSimulator, BacnetIpSimulatorConfig};
use rustman_protocol_ethernet_ip::{EthernetIpSimulator, EthernetIpSimulatorConfig};
use rustman_protocol_fins::{OmronFinsSimulator, OmronFinsSimulatorConfig};
use rustman_protocol_mc::{MitsubishiMcSimulator, MitsubishiMcSimulatorConfig};
use rustman_protocol_modbus::{ModbusScenario, ModbusSimulator, ModbusSimulatorConfig};
use rustman_protocol_opcua::{OpcUaSimulator, OpcUaSimulatorConfig};
use rustman_protocol_s7::{SiemensS7Simulator, SiemensS7SimulatorConfig};
use serde_json::json;
use tracing_subscriber::EnvFilter;

type CliResult = Result<(), Box<dyn std::error::Error>>;

#[derive(Debug, Parser)]
#[command(
    name = "rustman-iot-sim",
    about = "Pure Rust industrial protocol simulators"
)]
struct Arguments {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Start a deterministic BACnet/IP device simulator.
    BacnetIp {
        #[arg(long, default_value = "127.0.0.1:0")]
        bind: SocketAddr,
        #[arg(long, default_value_t = 389_001)]
        device_instance: u32,
    },
    /// Start a deterministic EtherNet/IP explicit-messaging simulator.
    EthernetIp {
        #[arg(long, default_value = "127.0.0.1:0")]
        bind: SocketAddr,
    },
    /// Start a deterministic Modbus TCP simulator.
    Modbus {
        #[arg(long, default_value = "127.0.0.1:0")]
        bind: SocketAddr,
        #[arg(long, default_value_t = 65_536)]
        memory_size: usize,
        #[arg(long, default_value_t = 0)]
        response_delay_ms: u64,
        #[arg(long)]
        reject_every: Option<NonZeroU64>,
        /// Load deterministic address values from a JSON scenario file.
        #[arg(long)]
        scenario: Option<PathBuf>,
    },
    /// Start a deterministic anonymous OPC UA simulator.
    OpcUa {
        #[arg(long, default_value = "127.0.0.1:0")]
        bind: SocketAddr,
        #[arg(long, default_value = "/")]
        endpoint_path: String,
    },
    /// Start a deterministic Siemens `S7Comm` PLC simulator.
    SiemensS7 {
        #[arg(long, default_value = "127.0.0.1:0")]
        bind: SocketAddr,
        #[arg(long, default_value_t = 65_536)]
        memory_size: usize,
        #[arg(long, default_value_t = 8)]
        max_connections: usize,
    },
    /// Start a deterministic Omron FINS/TCP PLC simulator.
    OmronFins {
        #[arg(long, default_value = "127.0.0.1:0")]
        bind: SocketAddr,
        #[arg(long, default_value_t = 65_536)]
        memory_words: usize,
        #[arg(long, default_value_t = 8)]
        max_connections: usize,
        #[arg(long, default_value_t = 1)]
        server_node: u8,
    },
    /// Start a deterministic Mitsubishi MC/SLMP Binary 3E/4E PLC simulator.
    MitsubishiMc {
        #[arg(long, default_value = "127.0.0.1:0")]
        bind: SocketAddr,
        #[arg(long, default_value_t = 65_536)]
        memory_points: usize,
        #[arg(long, default_value_t = 8)]
        max_connections: usize,
    },
}

#[tokio::main]
async fn main() -> CliResult {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::from_default_env())
        .with_writer(std::io::stderr)
        .init();

    run(Arguments::parse().command).await
}

async fn run(command: Command) -> CliResult {
    match command {
        Command::BacnetIp {
            bind,
            device_instance,
        } => run_bacnet_ip(bind, device_instance).await,
        Command::EthernetIp { bind } => run_ethernet_ip(bind).await,
        Command::Modbus {
            bind,
            memory_size,
            response_delay_ms,
            reject_every,
            scenario,
        } => run_modbus(bind, memory_size, response_delay_ms, reject_every, scenario).await,
        Command::OpcUa {
            bind,
            endpoint_path,
        } => run_opcua(bind, endpoint_path).await,
        Command::SiemensS7 {
            bind,
            memory_size,
            max_connections,
        } => run_siemens_s7(bind, memory_size, max_connections).await,
        Command::OmronFins {
            bind,
            memory_words,
            max_connections,
            server_node,
        } => run_omron_fins(bind, memory_words, max_connections, server_node).await,
        Command::MitsubishiMc {
            bind,
            memory_points,
            max_connections,
        } => run_mitsubishi_mc(bind, memory_points, max_connections).await,
    }
}

async fn run_bacnet_ip(bind: SocketAddr, device_instance: u32) -> CliResult {
    let simulator = BacnetIpSimulator::start(BacnetIpSimulatorConfig {
        bind,
        device_instance,
        ..BacnetIpSimulatorConfig::default()
    })
    .await?;
    println!(
        "{}",
        serde_json::to_string(&json!({
            "event": "ready",
            "protocol": "bacnet-ip",
            "address": simulator.address(),
            "device_instance": device_instance,
            "objects": [
                "analog-value:1",
                "analog-value:2",
                "binary-value:1",
                "integer-value:1",
                "character-string-value:1"
            ],
        }))?
    );
    tokio::signal::ctrl_c().await?;
    simulator.shutdown().await?;
    Ok(())
}

async fn run_ethernet_ip(bind: SocketAddr) -> CliResult {
    let simulator = EthernetIpSimulator::start(EthernetIpSimulatorConfig {
        bind,
        ..EthernetIpSimulatorConfig::default()
    })
    .await?;
    println!(
        "{}",
        serde_json::to_string(&json!({
            "event": "ready",
            "protocol": "ethernet-ip",
            "address": simulator.address(),
            "tags": [
                "Counter",
                "Enabled",
                "Temperature",
                "Pressure",
                "Message",
                "Counters",
                "Samples"
            ],
        }))?
    );
    tokio::signal::ctrl_c().await?;
    simulator.shutdown().await?;
    Ok(())
}

async fn run_modbus(
    bind: SocketAddr,
    memory_size: usize,
    response_delay_ms: u64,
    reject_every: Option<NonZeroU64>,
    scenario: Option<PathBuf>,
) -> CliResult {
    let scenario = scenario
        .map(std::fs::read_to_string)
        .transpose()?
        .map(|contents| serde_json::from_str::<ModbusScenario>(&contents))
        .transpose()?
        .unwrap_or_default();
    let simulator = ModbusSimulator::start(ModbusSimulatorConfig {
        bind,
        memory_size,
        scenario,
        devices: Vec::new(),
        points: Vec::new(),
        fault_profile: FaultProfile {
            response_delay_ms,
            reject_every,
        },
    })
    .await?;
    println!(
        "{}",
        serde_json::to_string(&json!({
            "event": "ready",
            "protocol": "modbus-tcp",
            "address": simulator.address(),
        }))?
    );
    tokio::signal::ctrl_c().await?;
    simulator.shutdown().await?;
    Ok(())
}

async fn run_opcua(bind: SocketAddr, endpoint_path: String) -> CliResult {
    let simulator = OpcUaSimulator::start(OpcUaSimulatorConfig {
        bind,
        endpoint_path,
        ..OpcUaSimulatorConfig::default()
    })
    .await?;
    println!(
        "{}",
        serde_json::to_string(&json!({
            "event": "ready",
            "protocol": "opc-ua",
            "address": simulator.address(),
            "path": simulator.endpoint_path(),
            "namespace_index": simulator.namespace_index(),
            "nodes": ["temperature", "pressure", "counter", "enabled", "message"],
        }))?
    );
    tokio::signal::ctrl_c().await?;
    simulator.shutdown().await?;
    Ok(())
}

async fn run_siemens_s7(bind: SocketAddr, memory_size: usize, max_connections: usize) -> CliResult {
    let simulator = SiemensS7Simulator::start(SiemensS7SimulatorConfig {
        bind,
        memory_size,
        max_connections,
        ..SiemensS7SimulatorConfig::default()
    })
    .await?;
    println!(
        "{}",
        serde_json::to_string(&json!({
            "event": "ready",
            "protocol": "siemens-s7",
            "address": simulator.address(),
            "rack": 0,
            "slot": 2,
            "sample_addresses": [
                "DB1.DBX0.0",
                "DB1.DBB1",
                "DB1.DBW2",
                "DB1.DBD4",
                "DB1.DBD8",
                "DB1.DBD12",
                "M0.1",
                "QB1",
                "IB1"
            ],
        }))?
    );
    tokio::signal::ctrl_c().await?;
    simulator.shutdown().await?;
    Ok(())
}

async fn run_omron_fins(
    bind: SocketAddr,
    memory_words: usize,
    max_connections: usize,
    server_node: u8,
) -> CliResult {
    let simulator = OmronFinsSimulator::start(OmronFinsSimulatorConfig {
        bind,
        memory_words,
        max_connections,
        server_node,
        ..OmronFinsSimulatorConfig::default()
    })
    .await?;
    println!(
        "{}",
        serde_json::to_string(&json!({
            "event": "ready",
            "protocol": "omron-fins",
            "transport": "tcp",
            "address": simulator.address(),
            "server_node": server_node,
            "word_order": "CDAB",
            "sample_addresses": [
                "D100",
                "D102",
                "D104",
                "D106",
                "CIO0.1",
                "W10.3",
                "H20.0",
                "A0",
                "E0.100"
            ],
        }))?
    );
    tokio::signal::ctrl_c().await?;
    simulator.shutdown().await?;
    Ok(())
}

async fn run_mitsubishi_mc(
    bind: SocketAddr,
    memory_points: usize,
    max_connections: usize,
) -> CliResult {
    let simulator = MitsubishiMcSimulator::start(MitsubishiMcSimulatorConfig {
        bind,
        memory_points,
        max_connections,
        ..MitsubishiMcSimulatorConfig::default()
    })
    .await?;
    println!(
        "{}",
        serde_json::to_string(&json!({
            "event": "ready",
            "protocol": "mitsubishi-mc",
            "transport": "tcp",
            "frames": ["Binary 3E", "Binary 4E"],
            "address": simulator.address(),
            "sample_addresses": ["D100", "D102", "D104", "W10", "M0", "M1", "M2", "X10"],
        }))?
    );
    tokio::signal::ctrl_c().await?;
    simulator.shutdown().await?;
    Ok(())
}
