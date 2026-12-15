use std::error::Error;
use std::net::SocketAddr;
use std::time::Duration;

use clap::{Parser, ValueEnum};
use rustman_simulator::SimulatorManager;
use rustman_simulator_api::{
    SimulatorCommand, SimulatorControlPort, SimulatorKind, SimulatorProfile, SimulatorResult,
};

mod mqtt_worker;

#[derive(Parser)]
#[command(
    name = "rustman-sim",
    about = "Rustman local network service simulator"
)]
struct Cli {
    #[arg(value_enum)]
    protocol: Protocol,
    #[arg(long, default_value = "127.0.0.1:0")]
    bind: SocketAddr,
    #[arg(long, default_value = "basic")]
    scenario: String,
    #[arg(long, default_value_t = 0)]
    seed: u64,
    #[arg(long)]
    allow_network: bool,
    #[arg(long)]
    json: bool,
    #[arg(long, value_name = "MILLISECONDS")]
    duration_ms: Option<u64>,
}

#[derive(Clone, Copy, ValueEnum)]
enum Protocol {
    Grpc,
    Http,
    WebSocket,
    Graphql,
    Sse,
    SocketIo,
    Mqtt,
    Tcp,
    Udp,
    OAuth,
}

impl From<Protocol> for SimulatorKind {
    fn from(protocol: Protocol) -> Self {
        match protocol {
            Protocol::Grpc => Self::Grpc,
            Protocol::Http => Self::Http,
            Protocol::WebSocket => Self::WebSocket,
            Protocol::Graphql => Self::Graphql,
            Protocol::Sse => Self::Sse,
            Protocol::SocketIo => Self::SocketIo,
            Protocol::Mqtt => Self::Mqtt,
            Protocol::Tcp => Self::Tcp,
            Protocol::Udp => Self::Udp,
            Protocol::OAuth => Self::OAuth,
        }
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    if mqtt_worker::is_worker_invocation() {
        return mqtt_worker::run().await;
    }
    let cli = Cli::parse();
    let kind = SimulatorKind::from(cli.protocol);
    let manager = SimulatorManager::default();
    let result = manager
        .execute(SimulatorCommand::Start {
            profile: SimulatorProfile {
                name: format!("Local {} service", kind.label()),
                kind,
                bind: cli.bind,
                scenario: cli.scenario,
                seed: cli.seed,
                allow_non_loopback: cli.allow_network,
                config: if kind == SimulatorKind::Http {
                    rustman_simulator_api::SimulatorConfig::Http(Default::default())
                } else {
                    rustman_simulator_api::SimulatorConfig::Basic
                },
            },
        })
        .await?;
    let SimulatorResult::Started(instance) = result else {
        return Err("simulator did not return a started instance".into());
    };
    if cli.json {
        println!("{}", serde_json::to_string(&instance)?);
    } else {
        println!("{} simulator is ready", instance.profile.kind.label());
        for endpoint in &instance.endpoints {
            println!("{}: {}", endpoint.name, endpoint.uri);
        }
        println!("Press Ctrl-C to stop");
    }
    if let Some(duration_ms) = cli.duration_ms {
        tokio::time::sleep(Duration::from_millis(duration_ms)).await;
    } else {
        tokio::signal::ctrl_c().await?;
    }
    manager
        .execute(SimulatorCommand::Stop {
            simulator_id: instance.id,
        })
        .await?;
    Ok(())
}
