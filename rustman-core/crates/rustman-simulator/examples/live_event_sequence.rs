//! Finite real-peer qualification of application-owned service event sequences.
#[path = "support/live_peer.rs"]
mod peers;
use peers::{Peer, Result, event, inventory};
use rustman_application::simulators::{
    event_sequence::{EventSequence, EventStep, SequenceEnd},
    local_simulators,
};
use rustman_simulator::SimulatorManager;
use rustman_simulator_api::*;
use std::{path::PathBuf, time::Duration};
use tokio_util::sync::CancellationToken;
fn sequence(kind: SimulatorKind, markers: &[(&str, u64)]) -> EventSequence {
    EventSequence {
        steps: markers
            .iter()
            .map(|(name, delay)| EventStep {
                event: event(kind, name),
                delay_ms: *delay,
            })
            .collect(),
    }
}
async fn qualify(kind: SimulatorKind) -> Result<()> {
    let manager = SimulatorManager::default();
    let (service, _) = local_simulators(manager.clone());
    let instance = service.start(SimulatorProfile::loopback(kind)).await?;
    let mut first = Peer::connect(kind, instance.bound_address, "first").await?;
    let first_id = inventory(&manager, &instance.id, 1).await?[0].clone();
    let mut second = Peer::connect(kind, instance.bound_address, "second").await?;
    inventory(&manager, &instance.id, 2).await?;
    let (tx, _) = tokio::sync::watch::channel(Default::default());
    let report = service
        .run_event_sequence(
            instance.id.clone(),
            kind,
            sequence(kind, &[("first-1", 0), ("first-2", 1)]),
            LiveEventTarget::Selected {
                peer_ids: vec![first_id.clone()],
            },
            CancellationToken::new(),
            tx,
        )
        .await?;
    assert!(matches!(report.end, SequenceEnd::Completed));
    assert_eq!(report.progress.queued_steps, 2);
    assert_eq!(report.progress.receivers, 1);
    first.expect("first-1").await?;
    first.expect("first-2").await?;
    let (tx, _) = tokio::sync::watch::channel(Default::default());
    service
        .run_event_sequence(
            instance.id.clone(),
            kind,
            sequence(kind, &[("all-1", 0), ("all-2", 0)]),
            LiveEventTarget::All,
            CancellationToken::new(),
            tx,
        )
        .await?;
    first.expect("all-1").await?;
    first.expect("all-2").await?;
    second.expect("all-1").await?;
    second.expect("all-2").await?;

    // A later peer is not silently added to the sequence's captured receiver set.
    let (tx, mut rx) = tokio::sync::watch::channel(Default::default());
    let controller = service.clone();
    let id = instance.id.clone();
    let job = tokio::spawn(async move {
        controller
            .run_event_sequence(
                id,
                kind,
                sequence(kind, &[("captured-only", 200)]),
                LiveEventTarget::All,
                CancellationToken::new(),
                tx,
            )
            .await
    });
    rx.changed().await?;
    assert_eq!(rx.borrow().receivers, 2);
    let mut later = Peer::connect(kind, instance.bound_address, "later").await?;
    inventory(&manager, &instance.id, 3).await?;
    assert!(matches!(job.await??.end, SequenceEnd::Completed));
    first.expect("captured-only").await?;
    second.expect("captured-only").await?;
    service
        .send_live_event(instance.id.clone(), event(kind, "after-capture"))
        .await?;
    first.expect("after-capture").await?;
    second.expect("after-capture").await?;
    later.expect("after-capture").await?;

    let cancellation = CancellationToken::new();
    let cancel = cancellation.clone();
    let controller = service.clone();
    let id = instance.id.clone();
    let (tx, mut rx) = tokio::sync::watch::channel(Default::default());
    let job = tokio::spawn(async move {
        controller
            .run_event_sequence(
                id,
                kind,
                sequence(kind, &[("before-stop", 0), ("must-not-send", 30_000)]),
                LiveEventTarget::All,
                cancel,
                tx,
            )
            .await
    });
    while rx.borrow_and_update().queued_steps < 1 {
        rx.changed().await?;
    }
    cancellation.cancel();
    let report = tokio::time::timeout(Duration::from_secs(1), job).await???;
    assert!(matches!(report.end, SequenceEnd::Stopped) && !report.uncertain_step);
    assert_eq!(report.progress.queued_steps, 1);
    first.expect("before-stop").await?;
    second.expect("before-stop").await?;
    later.expect("before-stop").await?;

    let controller = service.clone();
    let id = instance.id.clone();
    let (tx, mut rx) = tokio::sync::watch::channel(Default::default());
    let job = tokio::spawn(async move {
        controller
            .run_event_sequence(
                id,
                kind,
                sequence(kind, &[("disconnected-target", 300)]),
                LiveEventTarget::All,
                CancellationToken::new(),
                tx,
            )
            .await
    });
    rx.changed().await?;
    first.close().await?;
    inventory(&manager, &instance.id, 2).await?;
    let report = job.await??;
    assert!(matches!(report.end, SequenceEnd::Failed(_)) && report.progress.queued_steps == 0);
    service
        .send_live_event(instance.id.clone(), event(kind, "after-failed-sequence"))
        .await?;
    second.expect("after-failed-sequence").await?;
    later.expect("after-failed-sequence").await?;
    let (tx, _) = tokio::sync::watch::channel(Default::default());
    assert!(
        service
            .run_event_sequence(
                instance.id.clone(),
                kind,
                EventSequence::default(),
                LiveEventTarget::All,
                CancellationToken::new(),
                tx
            )
            .await
            .is_err()
    );
    assert!(
        sequence(kind, &[("invalid-delay", 30_001)])
            .validate(kind)
            .is_err()
    );
    assert!(
        sequence(kind, &[("1", 30_000), ("2", 30_000), ("3", 1)])
            .validate(kind)
            .is_err()
    );

    let controller = service.clone();
    let id = instance.id.clone();
    let (tx, mut rx) = tokio::sync::watch::channel(Default::default());
    let job = tokio::spawn(async move {
        controller
            .run_event_sequence(
                id,
                kind,
                sequence(kind, &[("service-retired", 30_000)]),
                LiveEventTarget::All,
                CancellationToken::new(),
                tx,
            )
            .await
    });
    rx.changed().await?;
    service.stop(instance.id.clone()).await?;
    let report = tokio::time::timeout(Duration::from_secs(1), job).await???;
    assert!(
        matches!(report.end, SequenceEnd::Failed(_))
            && report.progress.queued_steps == 0
            && !report.uncertain_step
    );
    second.close().await?;
    later.close().await?;
    drop(tokio::net::TcpListener::bind(instance.bound_address).await?);
    service.shutdown().await?;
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
        .join(format!("live-event-sequence-{}", std::process::id()));
    std::fs::create_dir(&root)?;
    std::fs::write(
        root.join("result.txt"),
        "PASS: three protocols, selected and captured broadcast peers, ordered finite steps, late-peer exclusion, cancellation during delay, missing peer fail-closed, service Stop cancels long delay, bounds and port rebind. Queue counts are not delivery acknowledgements; internal loopback only.\n",
    )?;
    println!("PASS: finite service event sequences {}", root.display());
    Ok(())
}
