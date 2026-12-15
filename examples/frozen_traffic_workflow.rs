//! Real TCP acquisition continues independently of a bounded inspection snapshot.
#[path = "../src/gui/traffic.rs"]
mod traffic;

use anyhow::{Context, Result, ensure};
use rustman_application::protocol::*;
use rustman_network::TcpAdapter;
use std::time::Duration;
use tokio::{io::AsyncWriteExt, net::TcpListener, sync::mpsc};
use traffic::{TrafficQuery, TrafficRow, frozen::FrozenTraffic};

fn row(bytes: &[u8]) -> TrafficRow<'_> {
    TrafficRow {
        time: "fixture",
        source: "RX",
        message: "binary payload",
        destination: None,
        bytes: Some(bytes),
        semantics: "tcp-stream-fragment",
        mqtt_metadata: None,
    }
}
async fn receive(rx: &mut mpsc::Receiver<ProtocolEvent>, count: usize) -> Result<Vec<u8>> {
    let mut bytes = vec![];
    while bytes.len() < count {
        if let ProtocolEvent::MessageReceived { payload, .. } =
            rx.recv().await.context("event stream closed")?
        {
            bytes.extend(payload);
        }
    }
    Ok(bytes)
}

#[tokio::main]
async fn main() -> Result<()> {
    tokio::time::timeout(Duration::from_secs(15), qualify()).await?
}
async fn qualify() -> Result<()> {
    let root = std::path::PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?)
        .join(format!("frozen-traffic-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root)?;
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?.to_string();
    let (next, wait) = tokio::sync::oneshot::channel();
    let peer = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await?;
        stream.write_all(&[0, 255, 128, 1]).await?;
        wait.await?;
        stream.write_all(b"later").await?;
        Ok::<_, anyhow::Error>(())
    });
    let mut adapter = TcpAdapter::default();
    let id = SessionId::new("frozen-traffic")?;
    let (tx, mut rx) = mpsc::channel(32);
    adapter
        .connect(
            id.clone(),
            ProtocolConfig::Tcp(TcpConnectionConfig {
                address,
                timeout_ms: 3000,
            }),
            tx.clone(),
        )
        .await?;
    let mut live = receive(&mut rx, 4).await?;
    let frozen = FrozenTraffic::capture([row(&live)]);
    live.clear();
    next.send(()).map_err(|_| anyhow::anyhow!("peer closed"))?;
    live.extend(receive(&mut rx, 5).await?);
    peer.await??;
    adapter.disconnect(&id, tx).await?;
    ensure!(
        live == b"later" && frozen.rows[0].view().bytes == Some(&[0, 255, 128, 1]),
        "snapshot cannot retarget after clear/new traffic"
    );
    ensure!(
        frozen
            .matching(&TrafficQuery::new("hex:ff 80", "", "Received").map_err(anyhow::Error::msg)?)
            == vec![0]
    );
    let bounded = FrozenTraffic::capture((0..1100).map(|_| row(&[])));
    ensure!(
        bounded.rows.len() == 1000
            && bounded.skipped == 100
            && bounded.retained_bytes <= 2 * 1024 * 1024
    );
    ensure!(!frozen.captured_at.is_empty());
    let exported = frozen.export("tcp")
        .map_err(anyhow::Error::msg)?;
    let json: serde_json::Value = serde_json::from_slice(&exported)?;
    ensure!(json["captured_at"] == frozen.captured_at && json["skipped_at_capture"] == 0);
    let limited: serde_json::Value = serde_json::from_slice(&bounded.export("tcp").map_err(anyhow::Error::msg)?)?;
    ensure!(limited["skipped_at_capture"] == 100);
    ensure!(traffic::export_snapshot("tcp", frozen.rows.iter().map(|row| row.view())).is_ok());
    ensure!(
        json["entries"][0]["raw_hex"]
            .as_str()
            .context("raw hex")?
            .to_lowercase()
            .replace(' ', "")
            == "00ff8001"
    );
    std::fs::write(root.join("snapshot.json"), exported)?;
    std::fs::write(root.join("receipt.json"), b"{\"result\":\"passed\",\"live_acquisition_continued\":true,\"clear_did_not_retarget\":true,\"row_limit\":1000}")?;
    println!("Frozen traffic passed: {}", root.display());
    Ok(())
}
