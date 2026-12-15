//! Finite independent sender/receiver child processes over the typed notification boundary.
use rustman_iot_api::{
    snmp::{
        notification::{
            SnmpNotificationKind, SnmpNotificationSend, SnmpReceiverDefinition, SnmpReceiverStart,
            SnmpSendOutcome,
        },
        SnmpConnection,
    },
    BackendCommand, BackendResult,
};
use rustman_iot_client::ChildBackendClient;
use std::{net::SocketAddr, path::PathBuf, time::Duration};
use tokio::{
    net::UdpSocket,
    time::{sleep, timeout},
};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
const COMMUNITY: &str = "rustman-notification-process-fixture";

#[tokio::main]
async fn main() -> Result<()> {
    timeout(Duration::from_secs(20), workflow()).await?
}

async fn start(
    owner: &mut ChildBackendClient,
    config: SnmpReceiverStart,
) -> Result<(String, SocketAddr)> {
    let command = BackendCommand::StartSnmpReceiver { config };
    assert!(!format!("{command:?}").contains(COMMUNITY));
    match owner.request(command).await? {
        BackendResult::SnmpReceiverStarted { receiver_id, bind } => Ok((receiver_id, bind)),
        _ => Err("Expected explicit receiver start".into()),
    }
}
async fn workflow() -> Result<()> {
    let root = PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?).canonicalize()?;
    assert!(root.starts_with(std::path::PathBuf::from(std::env::var("RUSTMAN_WORK_DIR")?).canonicalize()?));
    let output = root.join(format!("snmp-notification-process-{}", std::process::id()));
    std::fs::create_dir(&output)?;
    let executable = std::env::var("RUSTMAN_IOTD_PATH")?;
    let mut receiver = ChildBackendClient::spawn(&executable)?;
    let mut sender = ChildBackendClient::spawn(&executable)?;
    let config = SnmpReceiverStart {
        definition: SnmpReceiverDefinition {
            bind: "127.0.0.1:0".parse()?,
            allowed_sources: vec!["127.0.0.1".parse()?],
        },
        community: COMMUNITY.into(),
        allow_network: false,
    };
    let (id, address) = start(&mut receiver, config.clone()).await?;
    let send = SnmpNotificationSend {
        target: SnmpConnection {
            host: "127.0.0.1".into(),
            port: address.port(),
            community: COMMUNITY.into(),
            timeout_ms: 500,
        },
        kind: SnmpNotificationKind::Trap,
        trap_oid: "1.3.6.1.4.1.99999.99".into(),
        uptime_ticks: 17,
        bindings: Vec::new(),
    };
    assert_eq!(
        sender
            .request(BackendCommand::SendSnmpNotification {
                config: send.clone()
            })
            .await?,
        BackendResult::SnmpNotificationSent(SnmpSendOutcome::DatagramSent)
    );
    let mut inform = send;
    inform.kind = SnmpNotificationKind::Inform;
    assert_eq!(
        sender
            .request(BackendCommand::SendSnmpNotification { config: inform })
            .await?,
        BackendResult::SnmpNotificationSent(SnmpSendOutcome::ReceiverAcknowledged)
    );
    let snapshot = timeout(Duration::from_secs(2), async {
        loop {
            let BackendResult::SnmpNotifications(snapshot) = receiver
                .request(BackendCommand::GetSnmpNotifications {
                    receiver_id: id.clone(),
                    after_sequence: 0,
                })
                .await?
            else {
                return Err("Expected notification snapshot".into());
            };
            if snapshot.last_sequence == 2 {
                return Ok::<_, Box<dyn std::error::Error + Send + Sync>>(snapshot);
            }
            sleep(Duration::from_millis(5)).await;
        }
    })
    .await??;
    assert_eq!(snapshot.events[0].kind, SnmpNotificationKind::Trap);
    assert_eq!(snapshot.events[1].kind, SnmpNotificationKind::Inform);
    assert!(snapshot
        .events
        .iter()
        .all(|event| event.source.ip().is_loopback()));
    assert!(!serde_json::to_string(&snapshot)?.contains(COMMUNITY));
    std::fs::write(
        output.join("observations.json"),
        serde_json::to_vec_pretty(&snapshot)?,
    )?;
    verify_ownership(&mut receiver, &config, id, address).await?;
    sender.shutdown().await?;
    let mut addresses = Vec::new();
    for _ in 0..4 {
        addresses.push(start(&mut receiver, config.clone()).await?.1);
    }
    assert!(start(&mut receiver, config).await.is_err());
    receiver.shutdown().await?;
    for address in addresses {
        drop(UdpSocket::bind(address).await?);
    }
    std::fs::write(output.join("result.txt"),"PASS: separate sender/receiver processes, typed trap/inform outcomes, bounded observations without community, explicit Stop, stale receiver rejection, four-owner cap and EOF socket release. No UI or external device claim.\n")?;
    println!("{}", output.display());
    Ok(())
}
async fn verify_ownership(
    owner: &mut ChildBackendClient,
    config: &SnmpReceiverStart,
    id: String,
    address: SocketAddr,
) -> Result<()> {
    assert!(owner
        .request(BackendCommand::GetSnmpNotifications {
            receiver_id: id.clone(),
            after_sequence: 99
        })
        .await
        .is_err());
    assert_eq!(
        owner
            .request(BackendCommand::StopSnmpReceiver {
                receiver_id: id.clone()
            })
            .await?,
        BackendResult::SnmpReceiverStopped
    );
    drop(UdpSocket::bind(address).await?);
    let mut replacement = config.clone();
    replacement.definition.bind = address;
    let (fresh, _) = start(owner, replacement).await?;
    assert_ne!(fresh, id);
    assert!(owner
        .request(BackendCommand::GetSnmpNotifications {
            receiver_id: id,
            after_sequence: 0
        })
        .await
        .is_err());
    let BackendResult::SnmpNotifications(snapshot) = owner
        .request(BackendCommand::GetSnmpNotifications {
            receiver_id: fresh.clone(),
            after_sequence: 0,
        })
        .await?
    else {
        return Err("Expected fresh notification owner".into());
    };
    assert_eq!(snapshot.events.len(), 0);
    assert_eq!(
        owner
            .request(BackendCommand::StopSnmpReceiver { receiver_id: fresh })
            .await?,
        BackendResult::SnmpReceiverStopped
    );
    Ok(())
}
