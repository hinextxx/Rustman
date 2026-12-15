//! Two real adapter peers qualify instance-scoped dispatch, not external interoperability.
#[path = "support/live_peer.rs"]
mod peers;
use peers::{Peer, Result, event, inventory};
use rustman_simulator::SimulatorManager;
use rustman_simulator_api::*;
use std::{path::PathBuf, time::Duration};
async fn qualify(kind: SimulatorKind) -> Result<()> {
    let manager = SimulatorManager::default();
    let SimulatorResult::Started(instance) = manager
        .execute(SimulatorCommand::Start {
            profile: SimulatorProfile::loopback(kind),
        })
        .await?
    else {
        return Err("Missing service".into());
    };
    assert!(inventory(&manager, &instance.id, 0).await?.is_empty());
    let mut first = Peer::connect(kind, instance.bound_address, "first").await?;
    let first_id = inventory(&manager, &instance.id, 1).await?[0].clone();
    let mut second = Peer::connect(kind, instance.bound_address, "second").await?;
    let ids = inventory(&manager, &instance.id, 2).await?;
    let second_id = ids.iter().find(|id| **id != first_id).unwrap().clone();
    let send = |marker: &str, target| SimulatorCommand::SendLiveEventTo {
        simulator_id: instance.id.clone(),
        event: event(kind, marker),
        target,
    };
    assert_eq!(
        manager
            .execute(send(
                "only-first",
                LiveEventTarget::Selected {
                    peer_ids: vec![first_id.clone()]
                }
            ))
            .await?,
        SimulatorResult::LiveEventQueued { receivers: 1 }
    );
    first.expect("only-first").await?;
    assert_eq!(
        manager
            .execute(send(
                "only-second",
                LiveEventTarget::Selected {
                    peer_ids: vec![second_id.clone()]
                }
            ))
            .await?,
        SimulatorResult::LiveEventQueued { receivers: 1 }
    );
    second.expect("only-second").await?;
    assert_eq!(
        manager.execute(send("all", LiveEventTarget::All)).await?,
        SimulatorResult::LiveEventQueued { receivers: 2 }
    );
    first.expect("all").await?;
    second.expect("all").await?;
    for peer_ids in [
        vec![],
        vec![first_id.clone(), first_id.clone()],
        vec!["missing".into()],
        vec![first_id.clone(), "missing".into()],
        vec![first_id.clone(); 129],
    ] {
        assert!(
            manager
                .execute(send(
                    "must-not-arrive",
                    LiveEventTarget::Selected { peer_ids }
                ))
                .await
                .is_err()
        );
    }
    let SimulatorResult::Started(other) = manager
        .execute(SimulatorCommand::Start {
            profile: SimulatorProfile::loopback(kind),
        })
        .await?
    else {
        return Err("Missing second service".into());
    };
    assert!(
        manager
            .execute(SimulatorCommand::SendLiveEventTo {
                simulator_id: other.id.clone(),
                event: event(kind, "foreign"),
                target: LiveEventTarget::Selected {
                    peer_ids: vec![first_id.clone()]
                }
            })
            .await
            .is_err()
    );
    first.close().await?;
    assert_eq!(
        inventory(&manager, &instance.id, 1).await?,
        vec![second_id.clone()]
    );
    assert!(
        manager
            .execute(send(
                "retired",
                LiveEventTarget::Selected {
                    peer_ids: vec![first_id, second_id]
                }
            ))
            .await
            .is_err()
    );
    assert_eq!(
        manager
            .execute(send("after-rejection", LiveEventTarget::All))
            .await?,
        SimulatorResult::LiveEventQueued { receivers: 1 }
    );
    second.expect("after-rejection").await?;
    second.close().await?;
    inventory(&manager, &instance.id, 0).await?;
    manager
        .execute(SimulatorCommand::Stop {
            simulator_id: instance.id.clone(),
        })
        .await?;
    assert!(
        manager
            .execute(SimulatorCommand::ListLivePeers {
                simulator_id: instance.id
            })
            .await
            .is_err()
    );
    manager
        .execute(SimulatorCommand::Stop {
            simulator_id: other.id,
        })
        .await?;
    drop(tokio::net::TcpListener::bind(instance.bound_address).await?);
    drop(tokio::net::TcpListener::bind(other.bound_address).await?);
    Ok(())
}
#[tokio::main]
async fn main() -> Result<()> {
    tokio::time::timeout(Duration::from_secs(90), async {
        for kind in [
            SimulatorKind::WebSocket,
            SimulatorKind::Sse,
            SimulatorKind::SocketIo,
        ] {
            qualify(kind).await?;
        }
        Ok::<_, Box<dyn std::error::Error + Send + Sync>>(())
    })
    .await??;
    let root = PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?)
        .join(format!("live-peer-targets-{}", std::process::id()));
    std::fs::create_dir(&root)?;
    std::fs::write(
        root.join("result.txt"),
        "PASS: two peers per WebSocket/SSE/Socket.IO service, explicit receiver inventory, selected versus broadcast, missing/duplicate/stale/foreign targets rejected without fallback or partial publication, disconnect cleanup, Stop and port rebind. Internal loopback only; queue admission is not receipt confirmation.\n",
    )?;
    println!("Scoped service peer acceptance passed: {}", root.display());
    Ok(())
}
