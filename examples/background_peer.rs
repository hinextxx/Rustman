//! Bounded loopback peers for the hidden desktop integration exercise.
use anyhow::{ensure, Context, Result};
use futures_util::SinkExt;
use std::{io::Write, time::Duration};
use tokio::{
    io::AsyncWriteExt as _,
    net::TcpListener,
    time::{sleep, timeout},
};
use tokio_tungstenite::{accept_async, tungstenite::Message};

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    let cycle = std::env::args()
        .nth(1)
        .context("Missing cycle")?
        .parse::<u8>()?;
    ensure!((1..=3).contains(&cycle));
    let tcp = TcpListener::bind("127.0.0.1:0").await?;
    let ws = TcpListener::bind("127.0.0.1:0").await?;
    println!("{} {}", tcp.local_addr()?.port(), ws.local_addr()?.port());
    std::io::stdout().flush()?;
    timeout(Duration::from_secs(32), async {
        let (mut socket, _) = tcp.accept().await?;
        socket.set_nodelay(true)?;
        let (other, _) = ws.accept().await?;
        other.set_nodelay(true)?;
        let mut frames = accept_async(other).await?;
        for index in 0..600 {
            socket.write_all(format!("{index:07}\n").as_bytes()).await?;
            frames
                .send(Message::text(format!("scope-{cycle}/{index}")))
                .await?;
            sleep(Duration::from_millis(6)).await;
        }
        socket.shutdown().await?;
        frames.close(None).await?;
        Ok::<_, anyhow::Error>(())
    })
    .await?
}
