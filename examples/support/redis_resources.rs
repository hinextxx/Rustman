//! Finite owner churn measurements; not GUI or hostile-peer resource guarantees.
use super::*;
use rustman_application::{
    domain::request::RedisPublicationDefinition,
    protocol::redis::publication::RedisPublishOutcome,
    redis::prepare_publication,
};
use rustman_network::redis::RedisPublishAdapter;
use std::{process::Command, time::Instant};

fn rss_kib() -> Result<u64, Error> {
    let output = Command::new("ps")
        .args(["-o", "rss=", "-p", &std::process::id().to_string()])
        .output()?;
    if !output.status.success() {
        return Err("Could not sample the acceptance process RSS".into());
    }
    Ok(std::str::from_utf8(&output.stdout)?.trim().parse()?)
}

pub(super) async fn measure(endpoint: &str, root: &std::path::Path) -> Result<(), Error> {
    let metrics = tokio::runtime::Handle::current().metrics();
    // The preceding fixture has joined its driver and drained every owned service.
    wait_for(|| metrics.num_alive_tasks() == 0).await?;
    let initial_rss = rss_kib()?;
    let mut samples = Vec::new();
    for cycle in 0..24 {
        let services = RedisServices::new(
            RedisAdapter,
            RedisPubSubAdapter,
            RedisPublishAdapter,
            RedisWriteAdapter,
        );
        let started = Instant::now();
        let reader = services
            .reads
            .connect(config(endpoint, 1500), CancellationToken::new())
            .await?;
        let (subscription, mut inbox) = services
            .subscriptions
            .subscribe(
                config(endpoint, 1500),
                RedisSubscriptionBinding::Exact(b"app:resources".to_vec()),
                CancellationToken::new(),
            )
            .await?;
        let connected_us = started.elapsed().as_micros();
        let active_tasks = metrics.num_alive_tasks();
        assert!(active_tasks >= 2);
        let mut draft = authored(endpoint, "app:resources", &"x".repeat(32768));
        draft.write.as_mut().unwrap().condition = RedisWriteCondition::Always;
        draft.publication = Some(RedisPublicationDefinition {
            channel: "app:resources".into(),
            payload: "r".repeat(4096),
            ..Default::default()
        });
        let operation_started = Instant::now();
        assert_eq!(
            services
                .writes
                .commit(
                    services.writes.review(&draft, &context())?,
                    CancellationToken::new()
                )
                .await?
                .outcome,
            RedisWriteOutcome::Applied
        );
        assert_eq!(
            reader
                .read(
                    RedisRead::Get {
                        key: b"app:resources".to_vec(),
                    },
                    CancellationToken::new()
                )
                .await?
                .reply,
            RedisReply::Value(RedisValue::Bytes(vec![b'x'; 32768]))
        );
        for _ in 0..8 {
            assert_eq!(
                services
                    .publications
                    .publish(
                        prepare_publication(&draft, &context())?,
                        CancellationToken::new()
                    )
                    .await?
                    .outcome,
                RedisPublishOutcome::Confirmed { receivers: 1 }
            );
            let receipt = tokio::time::timeout(DEADLINE, inbox.recv())
                .await?
                .ok_or("Resource cycle lost its subscribed receipt")?;
            assert_eq!(receipt.payload, vec![b'r'; 4096]);
        }
        let operation_us = operation_started.elapsed().as_micros();
        let active_rss = rss_kib()?;
        let shutdown_started = Instant::now();
        tokio::time::timeout(DEADLINE, services.shutdown()).await??;
        assert!(matches!(*reader.state().borrow(), RedisState::Closed(_)));
        assert!(inbox.recv().await.is_none());
        drop((services, reader, subscription, inbox, draft));
        wait_for(|| metrics.num_alive_tasks() == 0).await?;
        samples.push(json!({
            "cycle": cycle, "connect_us": connected_us, "operations_us": operation_us,
            "shutdown_us": shutdown_started.elapsed().as_micros(),
            "active_tasks": active_tasks, "closed_tasks": metrics.num_alive_tasks(),
            "active_rss_kib": active_rss, "closed_rss_kib": rss_kib()?
        }));
    }
    std::fs::write(
        root.join("resources.json"),
        serde_json::to_vec_pretty(&json!({
            "scope": "24 sequential independent read/PubSub/publication/reviewed-write owner cycles",
            "runtime": "default-dev example, two Tokio workers, public num_alive_tasks metric",
            "workload": "Per cycle: SET/GET 32768 bytes, eight 4096-byte publications and exact receipts, terminal drain",
            "initial_tasks": 0, "initial_rss_kib": initial_rss, "samples": samples,
            "limits": ["Finite trusted-peer workload, not GUI memory or hostile decoder bounds",
                       "RSS includes allocator retention; no universal memory ceiling",
                       "No optimization or before/after speedup is asserted"]
        }))?,
    )?;
    Ok(())
}
