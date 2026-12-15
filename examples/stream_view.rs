//! Explicit loopback/owned-PTY acceptance, not a unit test target.
use anyhow::{ensure, Context, Result};
use rustman_application::{
    protocol::*,
    stream_view::{ReceiveMode, StreamView, TextEnding, MAX_FRAME_BYTES},
};
use rustman_network::{SerialAdapter, TcpAdapter};
use std::time::Duration;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    sync::mpsc,
};

async fn receive(
    rx: &mut mpsc::Receiver<ProtocolEvent>,
    size: usize,
    view: &mut StreamView,
) -> Result<Vec<u8>> {
    tokio::time::timeout(Duration::from_secs(5), async {
        let mut raw = Vec::new();
        while raw.len() < size {
            match rx.recv().await.context("event source closed")? {
                ProtocolEvent::MessageReceived { payload, .. } => {
                    view.feed(&payload);
                    raw.extend(payload);
                }
                ProtocolEvent::Error { message, .. } => anyhow::bail!(message),
                _ => {}
            }
        }
        Ok(raw)
    })
    .await?
}

async fn exercise(a: String, b: String) -> Result<()> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?.to_string();
    let (continue_tx, continue_rx) = tokio::sync::oneshot::channel();
    let peer = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await?;
        let mut sent = [0; 6];
        stream.read_exact(&mut sent).await?;
        ensure!(&sent == b"ping\r\n", "exact explicit suffix on TCP");
        stream.write_all(b"one\ntw").await?;
        continue_rx.await?;
        let mut rest = b"o\nthree\n".to_vec();
        rest.extend(vec![b'x'; MAX_FRAME_BYTES + 100]);
        rest.extend(b"\nafter\npartial");
        stream.write_all(&rest).await?;
        Ok::<_, anyhow::Error>(rest)
    });
    let mut adapter = TcpAdapter::default();
    let id = SessionId::new("stream-view-tcp")?;
    let (tx, mut rx) = mpsc::channel(128);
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
    let mut payload = b"ping".to_vec();
    TextEnding::CrLf
        .append(&mut payload, true, MAX_TCP_SEND_BYTES)
        .map_err(anyhow::Error::msg)?;
    adapter
        .execute(&id, ProtocolOperation::TcpSend { payload }, tx.clone())
        .await?;
    let mut view = StreamView::default();
    view.configure(ReceiveMode::Delimiter(b'\n'))
        .map_err(anyhow::Error::msg)?;
    ensure!(receive(&mut rx, 6, &mut view).await? == b"one\ntw");
    ensure!(view.frames().front().unwrap() == b"one" && view.pending_bytes() == 2);
    continue_tx.send(()).unwrap();
    let rest = peer.await??;
    let received = receive(&mut rx, rest.len(), &mut view).await?;
    ensure!(
        received == rest,
        "raw receive remains byte exact even for discarded views"
    );
    ensure!(view.completed == 4 && view.oversized == 1);
    ensure!(view.frames().back().unwrap() == b"after");
    view.end();
    ensure!(view.pending_bytes() == 0 && view.incomplete_discarded == 7);
    adapter.disconnect(&id, tx).await?;
    view.begin();
    ensure!(view.frames().is_empty() && view.completed == 0);

    let mut left = SerialAdapter::default();
    let mut right = SerialAdapter::default();
    let left_id = SessionId::new("stream-view-serial-a")?;
    let right_id = SessionId::new("stream-view-serial-b")?;
    let (ltx, mut lrx) = mpsc::channel(128);
    let (rtx, mut rrx) = mpsc::channel(128);
    for (adapter, id, device, tx) in [
        (&mut left, &left_id, a, &ltx),
        (&mut right, &right_id, b, &rtx),
    ] {
        adapter
            .connect(
                id.clone(),
                ProtocolConfig::Serial(SerialConnectionConfig {
                    port: SerialConfig {
                        device,
                        virtual_port: true,
                        ..Default::default()
                    },
                    timeout_ms: 3000,
                }),
                tx.clone(),
            )
            .await?;
    }
    view.configure(ReceiveMode::Fixed(4))
        .map_err(anyhow::Error::msg)?;
    let mut raw_view = StreamView::default();
    let mut sent = b"serial".to_vec();
    TextEnding::Lf
        .append(&mut sent, true, MAX_SERIAL_SEND_BYTES)
        .map_err(anyhow::Error::msg)?;
    left.execute(
        &left_id,
        ProtocolOperation::SerialSend {
            payload: sent.clone(),
        },
        ltx.clone(),
    )
    .await?;
    ensure!(receive(&mut rrx, sent.len(), &mut raw_view).await? == sent);
    ensure!(raw_view.frames().is_empty() && raw_view.pending_bytes() == 0);
    right
        .execute(
            &right_id,
            ProtocolOperation::SerialSend {
                payload: vec![0, 255, 128],
            },
            rtx.clone(),
        )
        .await?;
    ensure!(receive(&mut lrx, 3, &mut view).await? == [0, 255, 128]);
    ensure!(view.frames().is_empty() && view.pending_bytes() == 3);
    let bytes: Vec<u8> = (0..600).map(|n| (n % 256) as u8).collect();
    right
        .execute(
            &right_id,
            ProtocolOperation::SerialSend {
                payload: bytes.clone(),
            },
            rtx.clone(),
        )
        .await?;
    ensure!(receive(&mut lrx, bytes.len(), &mut view).await? == bytes);
    ensure!(view.completed == 150 && view.frames().len() == 128 && view.evicted == 22);
    ensure!(view.pending_bytes() == 3);
    view.end();
    ensure!(view.incomplete_discarded == 3);
    ensure!(TextEnding::Lf.append(&mut vec![255], false, 100).is_err());
    ensure!(TextEnding::CrLf
        .append(&mut vec![0; 100], true, 100)
        .is_err());
    ensure!(view.configure(ReceiveMode::Fixed(0)).is_err());
    ensure!(view
        .configure(ReceiveMode::Fixed(MAX_FRAME_BYTES + 1))
        .is_err());
    left.disconnect(&left_id, ltx).await?;
    right.disconnect(&right_id, rtx).await?;
    println!("PASS: TCP exact suffix/split/coalesced/oversize/EOF/reset; owned serial duplex/fixed view/retention; raw bytes preserved; Hex and size guards");
    Ok(())
}

#[tokio::main]
async fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let a = args.next().context("owned socat PTY A path required")?;
    let b = args.next().context("owned socat PTY B path required")?;
    tokio::time::timeout(Duration::from_secs(30), exercise(a, b)).await?
}
