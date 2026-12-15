//! Finite production-Turso qualification; no listener or client execution is constructed.
use rustman_application::{
    desktop_workspace::DesktopWorkspace,
    documents::{DocumentKey, StorageError},
    domain::WorkspaceId,
    records::{RecordMutation, RecordStore},
    simulator::{LiveServiceEvent, SimulatorKind, WebSocketServicePayload},
    simulators::event_presets::{self, EventPreset},
    workspace_backup::{ArchiveInspection, ArchivePolicy, CaptureOptions},
};
use rustman_infrastructure::storage::{StorageLimits, TursoStorageClient};
use std::{path::PathBuf, sync::Arc, time::Duration};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    tokio::time::timeout(Duration::from_secs(60), qualify()).await?
}
async fn qualify() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let executable = PathBuf::from(args.next().ok_or("Missing storage helper")?);
    let root = PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?);
    if args.next().is_some() || !root.starts_with(std::path::PathBuf::from(std::env::var("RUSTMAN_WORK_DIR")?).canonicalize()?) {
        return Err("Isolated volume artifact root required".into());
    }
    let directory = root.join(format!("service-event-presets-{}", WorkspaceId::new()));
    std::fs::create_dir(&directory)?;
    let database = directory.join("workspace.db");
    let owner =
        TursoStorageClient::connect(&executable, &database, StorageLimits::default()).await?;
    let workspace =
        DesktopWorkspace::create(Arc::new(owner.clone()), "Service events".into()).await?;
    let id = workspace.workspace_id();
    let repository = workspace.service_event_presets();
    let fixtures = [
        (
            SimulatorKind::WebSocket,
            LiveServiceEvent::WebSocket {
                payload: WebSocketServicePayload::Binary {
                    bytes: vec![0, 255, 13, 10],
                },
            },
        ),
        (
            SimulatorKind::Sse,
            LiveServiceEvent::Sse {
                message: "exact\r\nbody".into(),
                event: "manual".into(),
                id: "not-a-replay-token".into(),
            },
        ),
        (
            SimulatorKind::SocketIo,
            LiveServiceEvent::SocketIo {
                message: "{\"id\":9007199254740993}".into(),
                event: "manual".into(),
                attachments: vec![vec![0, 255]],
            },
        ),
    ];
    for (kind, event) in &fixtures {
        let entry = EventPreset {
            name: "Reusable event".into(),
            event: event.clone(),
        };
        assert!(repository.load(*kind).await?.entries.is_empty());
        let saved = repository.save(*kind, None, vec![entry.clone()]).await?;
        assert_eq!(repository.load(*kind).await?.entries, vec![entry.clone()]);
        assert!(matches!(
            repository.save(*kind, None, vec![]).await,
            Err(StorageError::Conflict)
        ));
        assert!(
            repository
                .save(*kind, saved.revision, vec![entry.clone(), entry.clone()])
                .await
                .is_err()
        );
        let removed = repository.save(*kind, saved.revision, vec![]).await?;
        assert!(removed.revision != saved.revision);
        assert!(matches!(
            repository
                .save(*kind, saved.revision, vec![entry.clone()])
                .await,
            Err(StorageError::Conflict)
        ));
        repository
            .save(*kind, removed.revision, vec![entry])
            .await?;
    }
    let sse = EventPreset {
        name: "Wrong kind".into(),
        event: fixtures[1].1.clone(),
    };
    assert!(event_presets::validate(SimulatorKind::WebSocket, std::slice::from_ref(&sse)).is_err());
    assert!(event_presets::validate(SimulatorKind::Http, &[]).is_err());
    let mut crowd = Vec::new();
    for index in 0..17 {
        crowd.push(EventPreset {
            name: format!("Event {index}"),
            event: sse.event.clone(),
        });
    }
    assert!(event_presets::validate(SimulatorKind::Sse, &crowd).is_err());
    let invalid_json = EventPreset {
        name: "Invalid".into(),
        event: LiveServiceEvent::SocketIo {
            message: "not JSON".into(),
            event: "manual".into(),
            attachments: vec![],
        },
    };
    assert!(event_presets::validate(SimulatorKind::SocketIo, &[invalid_json]).is_err());
    let huge = EventPreset {
        name: "Huge".into(),
        event: LiveServiceEvent::SocketIo {
            message: "{}".into(),
            event: "manual".into(),
            attachments: vec![vec![255; 65536]],
        },
    };
    assert!(event_presets::validate(SimulatorKind::SocketIo, &[huge]).is_err());
    let other = DesktopWorkspace::create(Arc::new(owner.clone()), "Other workspace".into()).await?;
    assert!(
        other
            .service_event_presets()
            .load(SimulatorKind::Sse)
            .await?
            .entries
            .is_empty()
    );
    let archive = workspace
        .capture_backup(CaptureOptions::default(), None)
        .await?
        .encode_archive(ArchivePolicy::Portable)?;
    assert!(archive.contains("native-service-event-presets"));
    ArchiveInspection::parse(&archive, None).await?;
    std::fs::write(directory.join("workspace.json"), &archive)?;
    assert!(workspace.projection().await?.workspace.requests.is_empty());
    owner.close().await;
    let owner =
        TursoStorageClient::connect(&executable, &database, StorageLimits::default()).await?;
    let workspace = DesktopWorkspace::load(id, Arc::new(owner.clone())).await?;
    for (kind, event) in fixtures {
        let entries = workspace.service_event_presets().load(kind).await?.entries;
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].event, event);
    }
    // Unknown protocol keys are rejected by workspace archive validation, not skipped.
    owner
        .commit(&[RecordMutation {
            key: DocumentKey::new(format!("native-service-event-presets/{id}"), "unknown")?,
            expected_revision: None,
            value: Some("{}".into()),
        }])
        .await?;
    assert!(
        workspace
            .capture_backup(CaptureOptions::default(), None)
            .await
            .is_err()
    );
    owner.close().await;
    std::fs::write(
        directory.join("result.txt"),
        "PASS: three service payload types, exact binary/CRLF/JSON retention, CAS conflicts, tombstone reuse, independent workspace, size/name/protocol/JSON bounds, restart, archive inclusion and unknown-key rejection; no client or listener created\n",
    )?;
    println!("PASS: service event presets {}", directory.display());
    Ok(())
}
