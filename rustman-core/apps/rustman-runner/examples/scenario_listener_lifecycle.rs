//! Standalone qualification of bounded ownership around real WebSocket listeners.
use futures_util::{SinkExt, StreamExt};
use rustman_application::runner::scenario::scopes::{
    Cleanup, ListenerDriver, ListenerExit, ListenerScopes, ScopeEvent, ScopeFault, ScopeSink,
    MAX_EVENTS,
};
use std::{path::PathBuf, time::Duration};
use tokio_tungstenite::tungstenite::Message;
use tokio_util::sync::CancellationToken;

struct WebSocketListener {
    address: std::net::SocketAddr,
}
#[async_trait::async_trait]
impl ListenerDriver for WebSocketListener {
    async fn run(self: Box<Self>, sink: ScopeSink, cancel: CancellationToken) -> ListenerExit {
        let connection = tokio::select! { biased;
            () = cancel.cancelled() => return ListenerExit { fault:None, cleanup:Cleanup::Acknowledged },
            value = async {
                let stream = tokio::net::TcpStream::connect(self.address).await?;
                tokio_tungstenite::client_async(format!("ws://{}", self.address), stream).await
            } => value,
        };
        let Ok((mut socket, _)) = connection else {
            return ListenerExit {
                fault: Some(ScopeFault::Transport),
                cleanup: Cleanup::Acknowledged,
            };
        };
        sink.ready();
        let fault = loop {
            tokio::select! { biased;
                () = cancel.cancelled() => break None,
                message = socket.next() => match message {
                    Some(Ok(Message::Binary(body))) => {
                        if let Err(fault) = sink.emit(ScopeEvent { topic:None, body:body.to_vec(), retained:false }) { break Some(fault); }
                    }
                    Some(Ok(Message::Close(_))) | None => break Some(ScopeFault::Ended),
                    Some(Err(_)) => break Some(ScopeFault::Transport),
                    _ => {}
                }
            }
        };
        let cleanup = if socket.close(None).await.is_ok() {
            Cleanup::Acknowledged
        } else {
            Cleanup::Unacknowledged
        };
        ListenerExit { fault, cleanup }
    }
}

struct DelayedReady;
#[async_trait::async_trait]
impl ListenerDriver for DelayedReady {
    async fn run(self: Box<Self>, _: ScopeSink, cancel: CancellationToken) -> ListenerExit {
        cancel.cancelled().await;
        ListenerExit {
            fault: None,
            cleanup: Cleanup::Acknowledged,
        }
    }
}

struct StalledCleanup;
#[async_trait::async_trait]
impl ListenerDriver for StalledCleanup {
    async fn run(self: Box<Self>, sink: ScopeSink, _: CancellationToken) -> ListenerExit {
        sink.ready();
        std::future::pending().await
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tokio::time::timeout(Duration::from_secs(30), qualify()).await??;
    Ok(())
}
async fn qualify() -> Result<(), Box<dyn std::error::Error>> {
    let root = PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?)
        .join("scenario-listeners")
        .join(rustman_application::domain::ExecutionId::new().to_string());
    tokio::fs::create_dir_all(&root).await?;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    let (sent, observed) = tokio::sync::oneshot::channel();
    let peer = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let mut socket = tokio_tungstenite::accept_async(stream).await.unwrap();
        socket
            .send(Message::Binary(vec![0, 255, 128].into()))
            .await
            .unwrap();
        let _ = sent.send(());
        let close = socket.next().await.unwrap().unwrap();
        assert!(close.is_close());
    });
    let scopes = ListenerScopes::default();
    let handle = scopes.start(
        "reply",
        Box::new(WebSocketListener { address }),
        Duration::from_secs(5),
    )?;
    let cancel = CancellationToken::new();
    handle.wait_ready(&cancel).await?;
    observed.await?;
    // The listener remains active between readiness and a later consumer step.
    tokio::time::sleep(Duration::from_millis(30)).await;
    assert_eq!(handle.next(&cancel).await?.body, [0, 255, 128]);
    assert!(matches!(
        scopes.start("reply", Box::new(DelayedReady), Duration::from_secs(1)),
        Err(ScopeFault::Duplicate)
    ));
    assert_eq!(
        scopes.close_all().await,
        vec![("reply".into(), Cleanup::Acknowledged)]
    );
    peer.await?;

    let waiting = scopes.start("waiting", Box::new(DelayedReady), Duration::from_secs(2))?;
    assert!(
        tokio::time::timeout(Duration::from_millis(20), waiting.wait_ready(&cancel))
            .await
            .is_err()
    );
    // Dropping the readiness future did not detach or forget the owner.
    assert_eq!(scopes.close_all().await[0].1, Cleanup::Acknowledged);
    let deadline = scopes.start(
        "deadline",
        Box::new(DelayedReady),
        Duration::from_millis(100),
    )?;
    assert_eq!(
        deadline.wait_ready(&cancel).await,
        Err(ScopeFault::TimedOut)
    );
    assert_eq!(scopes.close_all().await[0].1, Cleanup::Acknowledged);

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    let (sent, observed) = tokio::sync::oneshot::channel();
    let peer = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let mut socket = tokio_tungstenite::accept_async(stream).await.unwrap();
        for _ in 0..=MAX_EVENTS {
            let _ = socket.send(Message::Binary(vec![1].into())).await;
        }
        let _ = sent.send(());
        let _ = socket.next().await;
    });
    let overflow = scopes.start(
        "overflow",
        Box::new(WebSocketListener { address }),
        Duration::from_secs(2),
    )?;
    observed.await?;
    tokio::time::sleep(Duration::from_millis(60)).await;
    assert!(matches!(
        overflow.next(&cancel).await,
        Err(ScopeFault::Overflow)
    ));
    assert_eq!(scopes.close_all().await[0].1, Cleanup::Acknowledged);
    peer.await?;
    let stalled = scopes.start("stalled", Box::new(StalledCleanup), Duration::from_secs(10))?;
    stalled.wait_ready(&cancel).await?;
    assert_eq!(scopes.close_all().await[0].1, Cleanup::Unacknowledged);
    tokio::fs::write(root.join("qualification.json"), serde_json::to_vec_pretty(&serde_json::json!({"ready_buffered_binary":true,"duplicate_rejected":true,"dropped_wait_cleaned":true,"deadline_cleaned":true,"overflow_failed_closed":true,"external_device_qualification":false}))?).await?;
    println!("PASS: ready-before-consume, bounded overflow, dropped wait, finite deadline and owner cleanup; {}", root.display());
    Ok(())
}
