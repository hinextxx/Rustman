//! Qualify profile actions and cancellable waits against independent socket peers.
use rustman_simulator::SimulatorManager;
use rustman_simulator_api::*;
use std::{path::PathBuf, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream, UdpSocket},
    time::{timeout, Instant},
};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

#[tokio::main]
async fn main() -> Result<()> {
    timeout(Duration::from_secs(30), qualify()).await?
}

fn profile(kind: SimulatorKind, mode: &str, delay_ms: u64) -> SimulatorProfile {
    let mut profile = SimulatorProfile::loopback(kind);
    let config = SocketServerConfig {
        response_mode: mode.into(),
        response_hex: "00ff42".into(),
        delay_ms,
        ..Default::default()
    };
    profile.config = if kind == SimulatorKind::Tcp {
        SimulatorConfig::Tcp(config)
    } else {
        SimulatorConfig::Udp(config)
    };
    profile
}

async fn start(manager: &SimulatorManager, profile: SimulatorProfile) -> Result<SimulatorInstance> {
    // The same JSON profile used by persistence must preserve the selected action.
    let encoded = serde_json::to_vec(&profile)?;
    let profile = serde_json::from_slice(&encoded)?;
    let SimulatorResult::Started(instance) =
        manager.execute(SimulatorCommand::Start { profile }).await?
    else {
        return Err("Missing service instance".into());
    };
    Ok(instance)
}

async fn stop(manager: &SimulatorManager, instance: SimulatorInstance) -> Result<()> {
    timeout(
        Duration::from_secs(2),
        manager.execute(SimulatorCommand::Stop {
            simulator_id: instance.id,
        }),
    )
    .await??;
    if instance.profile.kind == SimulatorKind::Tcp {
        drop(TcpListener::bind(instance.bound_address).await?);
    } else {
        drop(UdpSocket::bind(instance.bound_address).await?);
    }
    Ok(())
}

async fn qualify() -> Result<()> {
    let root = PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?)
        .join(format!("socket-failures-{}", std::process::id()));
    std::fs::create_dir(&root)?;
    let manager = SimulatorManager::default();
    for kind in [SimulatorKind::Tcp, SimulatorKind::Udp] {
        for mode in ["echo", "fixed", "no_response"] {
            let instance = start(&manager, profile(kind, mode, 80)).await?;
            let sent = [0, 1, 255, 2];
            let mut reply = [0; 16];
            let started = Instant::now();
            if kind == SimulatorKind::Tcp {
                let mut peer = TcpStream::connect(instance.bound_address).await?;
                peer.write_all(&sent).await?;
                if mode == "no_response" {
                    assert!(timeout(Duration::from_millis(200), peer.read(&mut reply))
                        .await
                        .is_err());
                    // The profile consumes further fragments instead of closing the peer.
                    peer.write_all(&sent).await?;
                    assert!(timeout(Duration::from_millis(200), peer.read(&mut reply))
                        .await
                        .is_err());
                } else {
                    let expected: &[u8] = if mode == "echo" { &sent } else { &[0, 255, 66] };
                    peer.read_exact(&mut reply[..expected.len()]).await?;
                    assert_eq!(&reply[..expected.len()], expected);
                }
            } else {
                let peer = UdpSocket::bind("127.0.0.1:0").await?;
                peer.send_to(&sent, instance.bound_address).await?;
                if mode == "no_response" {
                    assert!(
                        timeout(Duration::from_millis(200), peer.recv_from(&mut reply))
                            .await
                            .is_err()
                    );
                } else {
                    let (count, sender) = peer.recv_from(&mut reply).await?;
                    assert_eq!(sender, instance.bound_address);
                    assert_eq!(
                        &reply[..count],
                        if mode == "echo" {
                            &sent[..]
                        } else {
                            &[0, 255, 66]
                        }
                    );
                }
            }
            assert!(started.elapsed() >= Duration::from_millis(70));
            stop(&manager, instance).await?;
        }
        // Wait for an actual receive event before stopping a 30-second delay.
        let mut events = manager.subscribe();
        let instance = start(&manager, profile(kind, "echo", 30_000)).await?;
        let mut tcp = None;
        let mut udp = None;
        if kind == SimulatorKind::Tcp {
            let mut peer = TcpStream::connect(instance.bound_address).await?;
            peer.write_all(b"pending").await?;
            tcp = Some(peer);
        } else {
            let peer = UdpSocket::bind("127.0.0.1:0").await?;
            peer.send_to(b"pending", instance.bound_address).await?;
            udp = Some(peer);
        }
        timeout(Duration::from_secs(2), async {
            while let Some(event) = events.recv().await {
                if matches!(event, SimulatorEvent::Traffic { ref simulator_id, direction: TrafficDirection::ClientToServer, .. } if simulator_id == &instance.id) { return; }
            }
            panic!("Missing service receive event");
        }).await?;
        stop(&manager, instance).await?;
        if let Some(mut peer) = tcp {
            assert_eq!(
                timeout(Duration::from_secs(1), peer.read(&mut [0; 1])).await??,
                0
            );
        }
        if let Some(peer) = udp {
            assert!(
                timeout(Duration::from_millis(120), peer.recv_from(&mut [0; 16]))
                    .await
                    .is_err()
            );
        }
    }
    let instance = start(
        &manager,
        profile(SimulatorKind::Tcp, "close_after_read", 20),
    )
    .await?;
    let mut peer = TcpStream::connect(instance.bound_address).await?;
    peer.write_all(b"first").await?;
    assert_eq!(peer.read(&mut [0; 1]).await?, 0);
    stop(&manager, instance).await?;
    for invalid in [
        profile(SimulatorKind::Udp, "close_after_read", 0),
        profile(SimulatorKind::Tcp, "unknown", 0),
        profile(SimulatorKind::Tcp, "echo", 30_001),
    ] {
        assert!(manager
            .execute(SimulatorCommand::Start { profile: invalid })
            .await
            .is_err());
    }
    std::fs::write(root.join("result.txt"), "PASS: TCP/UDP binary echo, fixed response, no-response without replay, bounded delay, TCP EOF after first read, TCP-only rejection, profile roundtrip, Stop during admitted 30-second waits, immediate port rebind\n")?;
    println!("PASS: socket service failure controls; {}", root.display());
    Ok(())
}
