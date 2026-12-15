//! Existing FINS frames are relayed unchanged; only TCP delivery is interrupted.
use rustman_iot_api::{ConnectionOptions, DataValue, Endpoint, OperationKind, OperationRequest};
use rustman_iot_runtime::ProtocolConnector;
use rustman_protocol_fins::{OmronFinsConnector, OmronFinsSimulator, OmronFinsSimulatorConfig};
use std::fmt::Write as _;
use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

#[tokio::main]
async fn main() -> Result<()> {
    tokio::time::timeout(Duration::from_secs(20), qualify()).await?
}
fn request(write: bool) -> OperationRequest {
    OperationRequest {
        operation: if write {
            OperationKind::Write
        } else {
            OperationKind::Read
        },
        target: "D100".into(),
        quantity: Some(1),
        value: write.then_some(DataValue::Unsigned(73)),
        options: BTreeMap::from([("data_type".into(), DataValue::Text("uint16".into()))]),
    }
}
async fn qualify() -> Result<()> {
    let root = PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?);
    if !root.starts_with(std::path::PathBuf::from(std::env::var("RUSTMAN_WORK_DIR")?).canonicalize()?) {
        return Err("Volume-scoped acceptance root required".into());
    }
    let directory = root.join(format!("fins-interrupted-exchange-{}", std::process::id()));
    std::fs::create_dir(&directory)?;
    let mut evidence = String::from(
        "Internal loopback; no codec or simulator changes; no physical-device claim.\n",
    );
    for cancel in [false, true] {
        for write in [false, true] {
            exercise(cancel, write).await?;
            writeln!(evidence, "PASS cancel={cancel} write={write}: partial response closes local stream; no replay; explicit reconnect/readback; listeners released.")?;
        }
    }
    std::fs::write(directory.join("result.txt"), evidence)?;
    println!("PASS: {}", directory.display());
    Ok(())
}
async fn exercise(cancel: bool, write: bool) -> Result<()> {
    let server = OmronFinsSimulator::start(OmronFinsSimulatorConfig::default()).await?;
    let server_address = server.address();
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let proxy_address = listener.local_addr()?;
    let armed = Arc::new(AtomicBool::new(false));
    let relay_armed = armed.clone();
    let (delivered, partial) = tokio::sync::oneshot::channel();
    let relay = tokio::spawn(async move {
        let (mut local, _) = listener.accept().await?;
        let mut remote = TcpStream::connect(server_address).await?;
        let mut outbound = [0; 4096];
        let mut inbound = [0; 4096];
        let mut delivered = Some(delivered);
        let mut interrupted = false;
        loop {
            tokio::select! {
                count = local.read(&mut outbound) => {
                    let count = match count {
                        Ok(count) => count,
                        Err(error) if interrupted && error.kind() == std::io::ErrorKind::ConnectionReset => return Ok(true),
                        Err(error) => return Err(error),
                    };
                    if count == 0 { return Ok::<_, std::io::Error>(interrupted); }
                    if interrupted { return Err(std::io::Error::other("Unexpected replay after interruption")); }
                    remote.write_all(&outbound[..count]).await?;
                }
                count = remote.read(&mut inbound) => {
                    let count = count?;
                    if count == 0 { return Err(std::io::Error::other("Unexpected service closure")); }
                    if relay_armed.load(Ordering::SeqCst) {
                        if !interrupted {
                            local.write_all(&inbound[..count.min(3)]).await?;
                            interrupted = true;
                            if let Some(delivered) = delivered.take() { let _ = delivered.send(()); }
                        }
                    } else { local.write_all(&inbound[..count]).await?; }
                }
            }
        }
    });
    let options = |address: std::net::SocketAddr| {
        ConnectionOptions::new(
            Endpoint::new("127.0.0.1", address.port()),
            Duration::from_millis(150),
        )
    };
    let mut client = OmronFinsConnector.connect(options(proxy_address)).await?;
    let original = client.execute(request(false)).await?.value;
    armed.store(true, Ordering::SeqCst);
    if cancel {
        let operation = client.execute(request(write));
        tokio::pin!(operation);
        tokio::select! {
            _ = partial => {},
            result = &mut operation => return Err(format!("Request completed before cancellation: {result:?}").into()),
        }
    } else {
        assert!(client.execute(request(write)).await.is_err());
        partial.await?;
    }
    // A partial frame cannot remain available for the next operation.
    assert!(
        tokio::time::timeout(Duration::from_secs(1), relay).await???,
        "Proxy did not observe the interrupted stream close"
    );
    assert!(
        client
            .execute(request(false))
            .await
            .unwrap_err()
            .to_string()
            .contains("disconnected")
    );
    client.disconnect().await?;
    let mut fresh = OmronFinsConnector.connect(options(server_address)).await?;
    let readback = fresh.execute(request(false)).await?.value;
    assert_eq!(
        readback,
        if write {
            DataValue::Unsigned(73)
        } else {
            original
        }
    );
    fresh.disconnect().await?;
    server.shutdown().await?;
    drop(TcpListener::bind(server_address).await?);
    drop(TcpListener::bind(proxy_address).await?);
    Ok(())
}
