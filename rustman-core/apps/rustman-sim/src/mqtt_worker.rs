use std::collections::HashMap;
use std::error::Error;
use std::io::{self, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::Duration;

use clap::Parser;
use rumqttd::{Broker, Config, ConnectionSettings, RouterConfig, ServerSettings};
use rustman_simulator_api::MqttServerConfig;
use tokio::net::TcpStream;
use tokio::sync::oneshot;

const BROKER_STARTUP_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Parser)]
struct WorkerCli {
    #[arg(long)]
    bind: SocketAddr,
}

pub fn is_worker_invocation() -> bool {
    std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("__mqtt-worker"))
}

pub async fn run() -> Result<(), Box<dyn Error>> {
    let cli = WorkerCli::parse_from(std::env::args_os().skip(1));
    let mut bytes = Vec::new();
    io::stdin().take(32769).read_to_end(&mut bytes)?;
    if bytes.len() > 32768 {
        return Err("MQTT configuration exceeds 32768 bytes".into());
    }
    let config: MqttServerConfig =
        serde_json::from_slice(&bytes).map_err(|_| "Invalid MQTT worker configuration")?;
    config.validate()?;
    let needs_gateway = config.tls.is_some()
        || config.transport == rustman_simulator_api::MqttServerTransport::Websocket;
    let public_listener = if needs_gateway {
        Some(tokio::net::TcpListener::bind(cli.bind).await?)
    } else {
        None
    };
    let broker_bind = if needs_gateway {
        let reservation = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        reservation.local_addr()?
    } else {
        cli.bind
    };
    let mut broker = Broker::new(broker_config(broker_bind, &config));
    let (result_sender, mut result_receiver) = oneshot::channel();
    std::thread::Builder::new()
        .name("rustman-mqtt-broker".into())
        .spawn(move || {
            let result = broker.start().map_err(|error| error.to_string());
            let _ = result_sender.send(result);
        })?;

    let probe_address = probe_address(broker_bind);
    let deadline = tokio::time::Instant::now() + BROKER_STARTUP_TIMEOUT;
    loop {
        if TcpStream::connect(probe_address).await.is_ok() {
            break;
        }
        match result_receiver.try_recv() {
            Ok(Ok(())) => return Err("MQTT broker stopped during startup".into()),
            Ok(Err(error)) => return Err(format!("MQTT broker failed to start: {error}").into()),
            Err(oneshot::error::TryRecvError::Closed) => {
                return Err("MQTT broker startup monitor closed".into());
            }
            Err(oneshot::error::TryRecvError::Empty) => {}
        }
        if tokio::time::Instant::now() >= deadline {
            return Err("MQTT broker startup timed out".into());
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    let gateway = if let Some(listener) = public_listener {
        Some(
            rustman_simulator::mqtt_gateway::spawn(
                listener,
                broker_bind,
                &config,
                tokio_util::sync::CancellationToken::new(),
            )
            .await?,
        )
    } else {
        None
    };
    println!(
        "{}",
        serde_json::json!({ "status": "ready", "bound_address": cli.bind })
    );
    io::stdout().lock().flush()?;
    if let Some(gateway) = gateway {
        let gateway = tokio_util::task::AbortOnDropHandle::new(gateway);
        tokio::select! {
            _ = gateway => Err("MQTT transport stopped".into()),
            _ = result_receiver => Err("MQTT broker stopped".into()),
        }
    } else {
        let _ = result_receiver.await;
        Err("MQTT broker stopped".into())
    }
}

fn broker_config(bind: SocketAddr, config: &MqttServerConfig) -> Config {
    let connections = ConnectionSettings {
        connection_timeout_ms: 5_000,
        max_payload_size: config.max_payload_bytes,
        max_inflight_count: config.max_inflight,
        auth: (!config.username.is_empty())
            .then(|| HashMap::from([(config.username.clone(), config.password.clone())])),
        external_auth: None,
        dynamic_filters: true,
    };
    let server = ServerSettings {
        name: "rustman-mqtt-v4".into(),
        listen: bind,
        tls: None,
        next_connection_delay_ms: 1,
        connections,
    };
    Config {
        router: RouterConfig {
            max_connections: config.max_connections,
            max_outgoing_packet_count: 200,
            max_segment_size: 1024 * 1024,
            max_segment_count: 10,
            ..RouterConfig::default()
        },
        v4: Some(HashMap::from([("rustman".into(), server)])),
        ..Config::default()
    }
}

fn probe_address(bind: SocketAddr) -> SocketAddr {
    let ip = match bind.ip() {
        IpAddr::V4(ip) if ip.is_unspecified() => IpAddr::V4(Ipv4Addr::LOCALHOST),
        IpAddr::V6(ip) if ip.is_unspecified() => IpAddr::V6(Ipv6Addr::LOCALHOST),
        ip => ip,
    };
    SocketAddr::new(ip, bind.port())
}
