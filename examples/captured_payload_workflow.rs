//! Exact payload reuse with Turso restart; intentionally no send operation.
use anyhow::{Result, ensure};
use rustman_application::{
    captured_payload::*,
    desktop_workspace::DesktopWorkspace,
    domain::request::*,
    payload_examples::{OperationPayload, PayloadExample},
};
use rustman_infrastructure::storage::{StorageLimits, TursoStorageClient};
use std::{path::PathBuf, sync::Arc, time::Duration};
#[tokio::main]
async fn main() -> Result<()> {
    tokio::time::timeout(Duration::from_secs(45), qualify()).await?
}
async fn qualify() -> Result<()> {
    let root = PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?)
        .join(format!("captured-payload-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root)?;
    let worker = PathBuf::from(std::env::var("CARGO_TARGET_DIR")?).join("debug/rustman-storaged");
    let db = root.join("workspace.db");
    let storage = TursoStorageClient::create_new(&worker, &db, StorageLimits::default()).await?;
    let result = async {
        let mut workspace =
            DesktopWorkspace::create(Arc::new(storage.clone()), "Captured payload".into()).await?;
        let mut mqtt = MqttDefinition {
            url: "mqtt://external.invalid:1883".into(),
            ..Default::default()
        };
        mqtt.publish.topic = "manual/topic".into();
        mqtt.publish.retain = true;
        let mqtt_before = mqtt.clone();
        let definitions = [
            (
                CapturedKind::WebSocketText,
                ProtocolDefinition::Websocket(WebSocketDefinition::default()),
                b"exact\r\ntext".to_vec(),
            ),
            (
                CapturedKind::WebSocketBinary,
                ProtocolDefinition::Websocket(WebSocketDefinition::default()),
                vec![0, 255, 128],
            ),
            (
                CapturedKind::Mqtt,
                ProtocolDefinition::Mqtt(mqtt),
                vec![0, 255, 128],
            ),
            (
                CapturedKind::Tcp,
                ProtocolDefinition::Tcp(SocketDraft::default()),
                vec![0, 255, 128],
            ),
            (
                CapturedKind::Udp,
                ProtocolDefinition::Udp(SocketDraft::default()),
                vec![0, 255, 128],
            ),
        ];
        let mut saved = Vec::new();
        for (kind, mut protocol, bytes) in definitions {
            let payload = CapturedPayload { kind, bytes };
            payload.apply(&mut protocol).map_err(anyhow::Error::msg)?;
            ensure!(
                CapturedPayload::from_definition(&protocol).map_err(anyhow::Error::msg)? == payload
            );
            if let ProtocolDefinition::Mqtt(input) = &protocol {
                ensure!(
                    input.publish.topic == mqtt_before.publish.topic
                        && input.publish.qos == mqtt_before.publish.qos
                        && input.publish.retain == mqtt_before.publish.retain
                        && input.url == mqtt_before.url
                );
            }
            let definition = RequestDefinition::new(format!("{kind:?}"), protocol);
            let id = workspace.create_definition(definition.clone()).await?;
            workspace.save_request(id, None).await?;
            let repository = workspace.operation_examples();
            let entries = vec![PayloadExample {
                name: "Exact capture".into(),
                body: OperationPayload::Captured(payload.clone()),
            }];
            let row = repository.replace(id, None, entries.clone()).await?;
            ensure!(repository.replace(id, None, entries).await.is_err());
            let mut wrong = payload.clone();
            wrong.kind = if kind == CapturedKind::Udp {
                CapturedKind::Mqtt
            } else {
                CapturedKind::Udp
            };
            ensure!(
                repository
                    .replace(
                        id,
                        row.revision,
                        vec![PayloadExample {
                            name: "Wrong owner".into(),
                            body: OperationPayload::Captured(wrong)
                        }]
                    )
                    .await
                    .is_err()
            );
            ensure!(
                workspace.opened_request(id)?.definition == definition,
                "Storing never edits request"
            );
            saved.push((id, payload));
        }
        ensure!(
            CapturedPayload {
                kind: CapturedKind::WebSocketText,
                bytes: vec![255]
            }
            .validate()
            .is_err()
        );
        ensure!(
            CapturedPayload {
                kind: CapturedKind::Tcp,
                bytes: vec![0; 256 * 1024 + 1]
            }
            .validate()
            .is_err()
        );
        ensure!(
            workspace
                .capture_backup(Default::default(), None)
                .await?
                .summary()
                .requests
                == 5
        );
        Ok::<_, anyhow::Error>((workspace.workspace_id(), saved))
    }
    .await;
    storage.close().await;
    let (workspace_id, entries) = result?;
    let storage =
        TursoStorageClient::connect_existing(&worker, &db, StorageLimits::default()).await?;
    let result = async {
        let workspace = DesktopWorkspace::load(workspace_id, Arc::new(storage.clone())).await?;
        for (id, body) in entries {
            ensure!(
                workspace.operation_examples().load(id).await?.entries[0].body
                    == OperationPayload::Captured(body)
            );
        }
        Ok::<_, anyhow::Error>(())
    }
    .await;
    storage.close().await;
    result?;
    println!(
        "PASS exact WS text/binary, MQTT/TCP/UDP bytes, unchanged destination/QoS/retain, bounded reuse, request-owned examples/CAS/backup/restart; zero sends: {}",
        root.display()
    );
    Ok(())
}
