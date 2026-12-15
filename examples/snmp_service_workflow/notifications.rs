//! Finite actual GUI owner workflow over real UDP and separate child processes.
use super::*;
use industrial::{snmp_receiver as receiver, snmp_sender as sender};
use rustman_iot_api::snmp::notification::{
    SnmpNotificationKind, SnmpReceiverDefinition, SnmpReceiverStart, SnmpSendOutcome,
};
use rustman_iot_application::snmp_notification::NotificationDraft;

async fn receive(
    events: &mut tokio::sync::mpsc::Receiver<receiver::Event>,
    id: &str,
) -> Result<receiver::Outcome> {
    let event = timeout(Duration::from_secs(10), events.recv())
        .await?
        .context("Receiver closed")?;
    ensure!(event.id == id, "Receiver generation changed");
    event.result.map_err(anyhow::Error::msg)
}
async fn sent(
    events: &mut tokio::sync::mpsc::Receiver<sender::Event>,
    id: &str,
) -> Result<Result<SnmpSendOutcome, String>> {
    let event = timeout(Duration::from_secs(10), events.recv())
        .await?
        .context("Sender closed")?;
    ensure!(event.id == id, "Sender generation changed");
    Ok(event.result)
}
pub async fn run(output: &std::path::Path) -> Result<()> {
    let (receiver, mut received) = receiver::spawn();
    let (sender, mut sent_events) = sender::spawn();
    let result = async {
        receiver
            .send(receiver::Request {
                id: "start".into(),
                cancel: CancellationToken::new(),
                command: receiver::Command::Start(SnmpReceiverStart {
                    definition: SnmpReceiverDefinition {
                        bind: "127.0.0.1:0".parse()?,
                        allowed_sources: vec!["127.0.0.1".parse()?],
                    },
                    community: COMMUNITY.into(),
                    allow_network: false,
                }),
            })
            .map_err(anyhow::Error::msg)?;
        let receiver::Outcome::Running { info, snapshot } = receive(&mut received, "start").await?
        else {
            anyhow::bail!("No listener")
        };
        ensure!(snapshot.events.is_empty());
        let mut draft = NotificationDraft {
            port: info.bind.port(),
            timeout_ms: 300,
            ..NotificationDraft::default()
        };
        draft = draft
            .add()
            .map_err(anyhow::Error::msg)?
            .edit(0, "value", &u64::MAX.to_string())
            .map_err(anyhow::Error::msg)?;
        let encoded = serde_json::to_string(&draft)?;
        ensure!(!encoded.contains(COMMUNITY) && !encoded.contains("community"));
        let key = DocumentKey::new("snmp-notification-definition", "acceptance")?;
        let worker =
            PathBuf::from(std::env::var("CARGO_TARGET_DIR")?).join("debug/rustman-storaged");
        let storage_root = output.join("notification-storage");
        std::fs::create_dir(&storage_root)?;
        let database = storage_root.join("definition.db");
        let storage =
            TursoStorageClient::create_new(&worker, &database, StorageLimits::default()).await?;
        let save = storage
            .commit(&[RecordMutation {
                key: key.clone(),
                expected_revision: None,
                value: Some(encoded.clone()),
            }])
            .await;
        storage.close().await;
        save?;
        let storage =
            TursoStorageClient::connect_existing(&worker, &database, StorageLimits::default())
                .await?;
        let records = storage.read(&[key]).await;
        storage.close().await;
        let records = records?;
        let restored: NotificationDraft = serde_json::from_str(
            records[0]
                .as_ref()
                .and_then(|r| r.value.as_deref())
                .context("Saved draft missing")?,
        )?;
        ensure!(draft == restored);
        let cancel = CancellationToken::new();
        cancel.cancel();
        sender
            .send(sender::Request {
                id: "before-send".into(),
                config: draft
                    .prepare(COMMUNITY.into())
                    .map_err(anyhow::Error::msg)?,
                cancel,
            })
            .map_err(anyhow::Error::msg)?;
        ensure!(sent(&mut sent_events, "before-send").await?.is_err());
        for (id, kind, expected) in [
            (
                "trap",
                SnmpNotificationKind::Trap,
                SnmpSendOutcome::DatagramSent,
            ),
            (
                "inform",
                SnmpNotificationKind::Inform,
                SnmpSendOutcome::ReceiverAcknowledged,
            ),
        ] {
            draft.kind = kind;
            sender
                .send(sender::Request {
                    id: id.into(),
                    config: draft
                        .prepare(COMMUNITY.into())
                        .map_err(anyhow::Error::msg)?,
                    cancel: CancellationToken::new(),
                })
                .map_err(anyhow::Error::msg)?;
            ensure!(
                sent(&mut sent_events, id)
                    .await?
                    .map_err(anyhow::Error::msg)?
                    == expected
            );
        }
        receiver
            .send(receiver::Request {
                id: "refresh".into(),
                cancel: CancellationToken::new(),
                command: receiver::Command::Refresh,
            })
            .map_err(anyhow::Error::msg)?;
        let receiver::Outcome::Running { snapshot, .. } = receive(&mut received, "refresh").await?
        else {
            anyhow::bail!("Listener lost")
        };
        ensure!(
            snapshot.events.len() == 2,
            "Canceled send emitted traffic or valid sends missing"
        );
        ensure!(snapshot
            .events
            .iter()
            .all(|e| e.bindings[0].value == DataValue::Unsigned(u64::MAX)));
        receiver
            .send(receiver::Request {
                id: "stop".into(),
                cancel: CancellationToken::new(),
                command: receiver::Command::Stop,
            })
            .map_err(anyhow::Error::msg)?;
        ensure!(matches!(
            receive(&mut received, "stop").await?,
            receiver::Outcome::Stopped
        ));
        let sink = UdpSocket::bind(info.bind).await?;
        draft.kind = SnmpNotificationKind::Inform;
        sender
            .send(sender::Request {
                id: "timeout".into(),
                config: draft
                    .prepare(COMMUNITY.into())
                    .map_err(anyhow::Error::msg)?,
                cancel: CancellationToken::new(),
            })
            .map_err(anyhow::Error::msg)?;
        let mut buf = [0u8; 8192];
        timeout(Duration::from_secs(2), sink.recv_from(&mut buf)).await??;
        ensure!(sent(&mut sent_events, "timeout").await?.is_err());
        ensure!(
            timeout(Duration::from_millis(400), sink.recv_from(&mut buf))
                .await
                .is_err(),
            "Timed-out send replayed"
        );
        let cancel = CancellationToken::new();
        sender
            .send(sender::Request {
                id: "cancel-in-flight".into(),
                config: draft
                    .prepare(COMMUNITY.into())
                    .map_err(anyhow::Error::msg)?,
                cancel: cancel.clone(),
            })
            .map_err(anyhow::Error::msg)?;
        timeout(Duration::from_secs(2), sink.recv_from(&mut buf)).await??;
        cancel.cancel();
        ensure!(sent(&mut sent_events, "cancel-in-flight").await?.is_err());
        ensure!(
            timeout(Duration::from_millis(400), sink.recv_from(&mut buf))
                .await
                .is_err(),
            "Canceled send replayed"
        );
        std::fs::write(
            output.join("notification-results.json"),
            serde_json::to_vec_pretty(&snapshot)?,
        )?;
        Ok::<_, anyhow::Error>(())
    }
    .await;
    let (rx, tx) = tokio::join!(receiver.shutdown(), sender.shutdown());
    rx.map_err(anyhow::Error::msg)?;
    tx.map_err(anyhow::Error::msg)?;
    result
}
