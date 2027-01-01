//! Sustained headless exercise of the production application adapters and Turso drafts.
//! Run with scripts/rustman/verify-sustained.py and isolated loopback peers.
use anyhow::{ensure, Context, Result};
use rustman_application::{nats::NatsService, redis::RedisPubSubService};
use rustman_infrastructure::simulator::assemble_local_simulators;
use rustman_network::{nats::NatsAdapter, redis::RedisPubSubAdapter};
use serde_json::{json, Value};
use std::{
    env, fs,
    num::NonZeroUsize,
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::time::{sleep, timeout, Instant, Interval, MissedTickBehavior};

#[path = "support/sustained_drafts.rs"]
mod drafts;
#[path = "support/sustained_network.rs"]
mod network;
#[path = "support/sustained_peers.rs"]
mod peers;

const DEADLINE: Duration = Duration::from_secs(8);

#[derive(Default)]
struct Samples(Vec<u64>);
impl Samples {
    fn record(&mut self, start: Instant) {
        self.0.push(start.elapsed().as_micros() as u64);
    }
    fn report(mut self) -> Result<Value> {
        ensure!(!self.0.is_empty(), "No observations");
        self.0.sort_unstable();
        let n = self.0.len();
        Ok(json!({
            "count": n,
            "p50_us": self.0[(n - 1) / 2],
            "p95_us": self.0[(n * 95).div_ceil(100) - 1],
            "max_us": self.0[n - 1],
        }))
    }
}

struct Fixture {
    redis_endpoint: String,
    nats_endpoint: String,
    root: PathBuf,
    worker: PathBuf,
    interval: Duration,
    idle: Duration,
    cycle: Duration,
    cycles: usize,
}

impl Fixture {
    fn timer(&self) -> Interval {
        let mut timer = tokio::time::interval(self.interval);
        // One outstanding exchange per protocol. Don't burst after a scheduler delay.
        timer.set_missed_tick_behavior(MissedTickBehavior::Skip);
        timer
    }

    async fn wait_ready(&self, epoch: usize) -> Result<()> {
        let marker = self.root.join(format!("ready-{epoch}"));
        timeout(Duration::from_secs(25), async {
            while !marker.exists() {
                sleep(Duration::from_millis(40)).await;
            }
        })
        .await
        .context("Waiting for owned peers")?;
        Ok(())
    }
}

async fn perform(fixture: &Fixture) -> Result<()> {
    let (services, _events) = assemble_local_simulators(NonZeroUsize::new(2).unwrap());
    let mut network = network::Network::new()?;
    let nats = NatsService::new(NatsAdapter);
    let redis = RedisPubSubService::new(RedisPubSubAdapter);
    let mut drafts = [
        drafts::Draft::create(&fixture.root, &fixture.worker, "first").await?,
        drafts::Draft::create(&fixture.root, &fixture.worker, "second").await?,
    ];
    let mut summary = vec![];
    let result = async {
        // The same edit loop without network traffic provides the baseline.
        let baseline = drafts::edit(
            &mut drafts,
            &fixture.worker,
            Instant::now() + fixture.idle,
            0,
        )
        .await?;
        println!("Idle baseline {baseline}");
        // Each cycle loses all four peers midway and explicitly connects again.
        for epoch in 0..fixture.cycles * 2 {
            fixture.wait_ready(epoch).await?;
            let instances = network.start(fixture, &services, epoch).await?;
            let start = Instant::now();
            let end = start + fixture.cycle / 2;
            fs::write(fixture.root.join("phase"), format!("load-{epoch}"))?;
            let (transport, nats_report, redis_report, drafts_report) = tokio::try_join!(
                network.traffic(fixture, epoch, end),
                peers::nats_load(fixture, &nats, epoch, end),
                peers::redis_load(fixture, &redis, epoch, end),
                drafts::edit(&mut drafts, &fixture.worker, end, epoch + 1),
            )?;
            let loaded_ms = start.elapsed().as_millis();
            let closing = Instant::now();
            network.stop(&services, instances).await?;
            let report = json!({
                "epoch": epoch,
                "load_ms": loaded_ms,
                "network": transport,
                "nats": nats_report,
                "redis": redis_report,
                "drafts": drafts_report,
                "simulator_stop_us": closing.elapsed().as_micros(),
            });
            println!("{report}");
            summary.push(report);
            if epoch % 2 == 1 {
                fs::write(fixture.root.join("phase"), format!("idle-{epoch}"))?;
                sleep(fixture.idle).await;
            }
        }
        Ok::<_, anyhow::Error>(baseline)
    }
    .await;
    let closing = Instant::now();
    let (transport, simulators, nats, redis) = tokio::join!(
        network.shutdown(),
        services.shutdown(),
        nats.shutdown(),
        redis.shutdown()
    );
    transport?;
    simulators?;
    nats?;
    redis?;
    let baseline = result?;
    let shutdown_us = closing.elapsed().as_micros();
    for protocol in ["nats", "redis"] {
        ensure!(
            summary
                .windows(2)
                .all(|w| w[0][protocol]["session"] != w[1][protocol]["session"]),
            "Reused {protocol} session"
        );
    }
    fs::write(
        fixture.root.join("workload.json"),
        serde_json::to_vec_pretty(&json!({
            "scope": "Headless application adapters, request editing and isolated storage",
            "internal_loopback": ["WebSocket", "MQTT"],
            "local_official_peers": ["NATS", "Redis"],
            "cycle_seconds": fixture.cycle.as_secs(),
            "cycles": fixture.cycles,
            "interval_ms": fixture.interval.as_millis(),
            "idle_seconds": fixture.idle.as_secs(),
            "baseline": baseline,
            "epochs": summary,
            "redis_overflow": "terminal and fenced",
            "shutdown_us": shutdown_us,
        }))?,
    )?;
    Ok(())
}

#[tokio::main(worker_threads = 4)]
async fn main() -> Result<()> {
    let root = PathBuf::from(
        env::args_os()
            .nth(1)
            .context("Run with scripts/rustman/verify-sustained.py")?,
    )
    .canonicalize()?;
    ensure!(
        root.parent()
            == Some(
                Path::new(&env::var("RUSTMAN_ACCEPTANCE_ROOT")?)
                    .canonicalize()?
                    .as_path()
            )
            && root
                .file_name()
                .context("Fixture")?
                .to_string_lossy()
                .starts_with("sustained-")
    );
    let spec: Value = serde_json::from_slice(&fs::read(root.join("fixture.json"))?)?;
    let read = |key: &str| spec[key].as_u64().context("Invalid fixture");
    let (cycles, seconds, idle) = (read("cycles")?, read("seconds")?, read("idle")?);
    ensure!(
        (1..=5).contains(&cycles)
            && (10..=600).contains(&seconds)
            && seconds % 2 == 0
            && (2..=60).contains(&idle)
    );
    let redis_port = u16::try_from(read("redis")?)?;
    let nats_port = u16::try_from(read("nats")?)?;
    let interval = read("interval_ms")?;
    ensure!(matches!(interval, 10 | 100));
    let fixture = Fixture {
        interval: Duration::from_millis(interval),
        idle: Duration::from_secs(idle),
        cycle: Duration::from_secs(seconds),
        cycles: usize::try_from(cycles)?,
        redis_endpoint: format!("redis://127.0.0.1:{redis_port}/0"),
        nats_endpoint: format!("nats://127.0.0.1:{nats_port}"),
        worker: PathBuf::from(env::var("CARGO_TARGET_DIR")?).join("debug/rustman-storaged"),
        root,
    };
    timeout(
        Duration::from_secs((seconds + idle + 50) * cycles + idle + 25),
        perform(&fixture),
    )
    .await?
}
