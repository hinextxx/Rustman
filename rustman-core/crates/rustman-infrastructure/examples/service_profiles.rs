//! Finite production-Turso workflow. Definitions remain inert; no runtime is constructed.
use rustman_application::{
    desktop_workspace::DesktopWorkspace,
    documents::{DocumentKey, StorageError},
    domain::{ServiceProfileId, WorkspaceId},
    records::{RecordMutation, RecordStore},
    simulator::{
        HttpResponseConfig, HttpRouteConfig, HttpRouteMethod, HttpServerTlsFiles, SimulatorConfig,
        SimulatorKind, SimulatorProfile,
    },
    simulators::profiles::{self, SavedServiceProfile},
    workspace_backup::{ArchiveInspection, ArchivePolicy, CaptureOptions},
};
use rustman_infrastructure::storage::{StorageLimits, TursoStorageClient};
use std::{path::PathBuf, sync::Arc, time::Duration};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    tokio::time::timeout(Duration::from_secs(90), qualify()).await?
}

async fn qualify() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let executable = PathBuf::from(args.next().ok_or("Missing storage helper")?);
    let root = PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?);
    if args.next().is_some() || !root.starts_with(std::path::PathBuf::from(std::env::var("RUSTMAN_WORK_DIR")?).canonicalize()?) {
        return Err("Isolated volume artifact root required".into());
    }
    let directory = root.join(format!("service-profiles-{}", WorkspaceId::new()));
    std::fs::create_dir(&directory)?;
    let database = directory.join("workspace.db");
    let owner =
        TursoStorageClient::connect(&executable, &database, StorageLimits::default()).await?;
    let workspace =
        DesktopWorkspace::create(Arc::new(owner.clone()), "Service profiles".into()).await?;
    let id = workspace.workspace_id();
    let repository = workspace.service_profiles();
    let mut fixtures = Vec::new();
    for kind in [
        SimulatorKind::Http,
        SimulatorKind::Graphql,
        SimulatorKind::WebSocket,
        SimulatorKind::Sse,
        SimulatorKind::SocketIo,
        SimulatorKind::Mqtt,
        SimulatorKind::Tcp,
        SimulatorKind::Udp,
        SimulatorKind::OAuth,
        SimulatorKind::Grpc,
        SimulatorKind::Coap,
    ] {
        let mut profile = SimulatorProfile::loopback(kind);
        profile.name = "Saved service".into();
        profile.seed = u64::MAX;
        if let SimulatorConfig::Http(config) = &mut profile.config {
            config.routes.push(HttpRouteConfig {
                name: "Exact response".into(),
                enabled: true,
                method: HttpRouteMethod::Get,
                path: "/saved".into(),
                response: HttpResponseConfig {
                    body: "{\"id\":9007199254740993}\r\n".into(),
                    ..Default::default()
                },
            });
            config.tls = Some(HttpServerTlsFiles {
                certificate_file: directory
                    .join("not-read-certificate.pem")
                    .display()
                    .to_string(),
                private_key_file: directory
                    .join("not-read-private-key.pem")
                    .display()
                    .to_string(),
                client_ca_file: None,
            });
        }
        if let SimulatorConfig::Graphql(config) = &mut profile.config {
            config.initial_counter = -17;
            config.error_message = "Configured failure".into();
            config.tick_message = "Configured tick".into();
        }
        if let SimulatorConfig::OAuth(config) = &mut profile.config {
            config.client_secret = "fixture-only-secret".into();
        }
        let entry = SavedServiceProfile {
            id: ServiceProfileId::new(),
            profile,
        };
        let mut copy = entry.clone();
        copy.id = ServiceProfileId::new();
        copy.profile.name = "Independent copy".into();
        assert!(repository.load(kind).await?.entries.is_empty());
        let initial = repository
            .save(kind, None, vec![entry.clone(), copy.clone()])
            .await?;
        assert_eq!(
            repository.load(kind).await?.entries,
            vec![entry.clone(), copy.clone()]
        );
        assert!(matches!(
            repository.save(kind, None, vec![]).await,
            Err(StorageError::Conflict)
        ));
        let mut renamed = entry.clone();
        renamed.profile.name = "Renamed service".into();
        renamed.profile.seed = 1;
        let updated = repository
            .save(kind, initial.revision, vec![renamed.clone(), copy.clone()])
            .await?;
        assert_eq!(updated.entries[0].id, entry.id);
        assert_eq!(updated.entries[1], copy);
        assert!(matches!(
            repository
                .save(kind, initial.revision, vec![entry.clone()])
                .await,
            Err(StorageError::Conflict)
        ));
        let deleted = repository
            .save(kind, updated.revision, vec![copy.clone()])
            .await?;
        assert_eq!(deleted.entries, vec![copy.clone()]);
        let empty = repository.save(kind, deleted.revision, vec![]).await?;
        assert!(empty.entries.is_empty());
        assert!(empty.revision.is_some());
        assert!(matches!(
            repository.save(kind, None, vec![entry.clone()]).await,
            Err(StorageError::Conflict)
        ));
        repository
            .save(kind, empty.revision, vec![entry.clone(), copy.clone()])
            .await?;
        fixtures.push((kind, vec![entry, copy]));
    }
    let sample = fixtures[0].1[0].clone();
    assert!(profiles::validate(SimulatorKind::Graphql, std::slice::from_ref(&sample)).is_err());
    assert!(profiles::validate(SimulatorKind::Http, &[sample.clone(), sample.clone()]).is_err());
    let mut wrong = sample.clone();
    wrong.id = ServiceProfileId::new();
    assert!(profiles::validate(SimulatorKind::Http, &[sample.clone(), wrong.clone()]).is_err());
    for name in ["", "   ", " trailing ", "control\nname"] {
        wrong.profile.name = name.into();
        assert!(profiles::validate(SimulatorKind::Http, &[wrong.clone()]).is_err());
    }
    wrong = sample.clone();
    wrong.profile.config = SimulatorConfig::Basic;
    assert!(profiles::validate(SimulatorKind::Http, &[wrong.clone()]).is_err());
    wrong = sample.clone();
    wrong.profile.bind = "0.0.0.0:8080".parse()?;
    assert!(profiles::validate(SimulatorKind::Http, &[wrong]).is_err());
    let crowd = (0..17)
        .map(|index| SavedServiceProfile {
            id: ServiceProfileId::new(),
            profile: SimulatorProfile {
                name: format!("Copy {index}"),
                ..sample.profile.clone()
            },
        })
        .collect::<Vec<_>>();
    assert!(profiles::validate(SimulatorKind::Http, &crowd).is_err());
    let mut large = sample.clone();
    if let SimulatorConfig::Http(config) = &mut large.profile.config {
        config.routes[0].response.body = "x".repeat(profiles::MAX_PROFILE_BYTES);
    }
    assert!(profiles::validate(SimulatorKind::Http, &[large.clone()]).is_err());
    if let SimulatorConfig::Http(config) = &mut large.profile.config {
        config.routes[0].response.body = "x".repeat(1_600_000);
    }
    assert!(profiles::validate(SimulatorKind::Http, &[large.clone()]).is_ok());
    let mut second = large.clone();
    second.id = ServiceProfileId::new();
    second.profile.name = "Second large".into();
    assert!(profiles::validate(SimulatorKind::Http, &[large, second]).is_err());
    let other = DesktopWorkspace::create(Arc::new(owner.clone()), "Other workspace".into()).await?;
    assert!(
        other
            .service_profiles()
            .load(SimulatorKind::Http)
            .await?
            .entries
            .is_empty()
    );
    assert!(workspace.projection().await?.workspace.requests.is_empty());
    let archive = workspace
        .capture_backup(CaptureOptions::default(), None)
        .await?
        .encode_archive(ArchivePolicy::Portable)?;
    assert!(archive.contains("native-network-service-profiles"));
    ArchiveInspection::parse(&archive, None).await?;
    std::fs::write(directory.join("workspace.json"), &archive)?;
    owner.close().await;
    let owner =
        TursoStorageClient::connect(&executable, &database, StorageLimits::default()).await?;
    let workspace = DesktopWorkspace::load(id, Arc::new(owner.clone())).await?;
    for (kind, entries) in &fixtures {
        assert_eq!(
            workspace.service_profiles().load(*kind).await?.entries,
            *entries
        );
    }
    assert!(!directory.join("not-read-private-key.pem").exists());
    // Mutate only this throwaway database to verify that permissive DTO defaults
    // cannot hide unsupported nested fields or silently erase saved settings.
    let key = DocumentKey::new(format!("native-network-service-profiles/{id}"), "graphql")?;
    let records = owner.read(std::slice::from_ref(&key)).await?;
    let record = records[0].as_ref().ok_or("Missing fixture record")?;
    let canonical = record.value.as_ref().ok_or("Missing fixture value")?;
    let mut revision = record.revision;
    for omit in [false, true] {
        let mut json: serde_json::Value = serde_json::from_str(canonical)?;
        let config = &mut json["entries"][0]["profile"]["config"]["value"];
        if omit {
            config.as_object_mut().unwrap().remove("initial_counter");
        } else {
            config["unknown_setting"] = serde_json::json!(42);
        }
        let revisions = owner
            .commit(&[RecordMutation {
                key: key.clone(),
                expected_revision: Some(revision),
                value: Some(json.to_string()),
            }])
            .await?;
        revision = revisions[0];
        assert!(
            workspace
                .service_profiles()
                .load(SimulatorKind::Graphql)
                .await
                .is_err()
        );
        assert!(
            workspace
                .capture_backup(CaptureOptions::default(), None)
                .await
                .is_err()
        );
        revision = owner
            .commit(&[RecordMutation {
                key: key.clone(),
                expected_revision: Some(revision),
                value: Some(canonical.clone()),
            }])
            .await?[0];
    }
    let mut wrong_owner: serde_json::Value = serde_json::from_str(canonical)?;
    wrong_owner["workspace"] = serde_json::json!(other.workspace_id());
    owner
        .commit(&[RecordMutation {
            key,
            expected_revision: Some(revision),
            value: Some(wrong_owner.to_string()),
        }])
        .await?;
    assert!(
        workspace
            .service_profiles()
            .load(SimulatorKind::Graphql)
            .await
            .is_err()
    );
    owner.close().await;
    std::fs::write(
        directory.join("result.txt"),
        "PASS: 11 typed protocol profiles; independent IDs, save/copy/rename/delete, CAS conflicts and tombstones, exact bodies/credentials/file references, count/size/name/type/exposure bounds, workspace isolation, archive inclusion, restart, strict nested current-format and owner rejection; no client or listener constructed\n",
    )?;
    println!("PASS: service profiles {}", directory.display());
    Ok(())
}
