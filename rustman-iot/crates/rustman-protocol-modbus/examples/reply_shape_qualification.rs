//! Retained upstream reproducer and owned-adapter TCP qualification, using public codecs only.
use rustman_iot_api::{DataValue, OperationKind, OperationRequest};
use rustman_iot_runtime::{ProtocolSession, RuntimeError};
use rustman_protocol_modbus::ModbusClient;
use std::{
    collections::BTreeMap,
    future::{Ready, ready},
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio_modbus::{
    ExceptionCode, Request, Response, Slave, SlaveRequest,
    client::{Reader, Writer},
    server::{Service, tcp::Server},
};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

#[derive(Clone)]
struct MalformedPeer(Arc<AtomicUsize>);
impl Service for MalformedPeer {
    type Request = SlaveRequest<'static>;
    type Response = Response;
    type Exception = ExceptionCode;
    type Future = Ready<std::result::Result<Response, ExceptionCode>>;
    fn call(&self, request: Self::Request) -> Self::Future {
        self.0.fetch_add(1, Ordering::SeqCst);
        ready(Ok(match request.request {
            Request::ReadHoldingRegisters(0, _) => Response::ReadHoldingRegisters(vec![1, 2]),
            Request::ReadHoldingRegisters(1, _) => Response::ReadHoldingRegisters(vec![1]),
            Request::ReadInputRegisters(_, _) => Response::ReadInputRegisters(vec![1, 2]),
            Request::ReadHoldingRegisters(_, count) => {
                Response::ReadHoldingRegisters(vec![7; usize::from(count)])
            }
            Request::ReadCoils(0, _) => Response::ReadCoils(vec![true; 8]),
            Request::ReadCoils(_, _) => Response::ReadCoils(vec![true; 16]),
            Request::ReadDiscreteInputs(_, _) => Response::ReadDiscreteInputs(vec![true; 8]),
            Request::WriteMultipleRegisters(address, values) => {
                Response::WriteMultipleRegisters(address + 1, u16::try_from(values.len()).unwrap())
            }
            Request::WriteMultipleCoils(address, values) => {
                Response::WriteMultipleCoils(address, u16::try_from(values.len() + 1).unwrap())
            }
            _ => return ready(Err(ExceptionCode::IllegalFunction)),
        }))
    }
}
fn read(target: &str, count: u32) -> OperationRequest {
    OperationRequest {
        operation: OperationKind::Read,
        target: target.into(),
        quantity: Some(count),
        value: None,
        options: BTreeMap::new(),
    }
}
fn write(target: &str, values: Vec<DataValue>) -> OperationRequest {
    OperationRequest {
        operation: OperationKind::Write,
        value: Some(DataValue::List(values)),
        ..read(target, 1)
    }
}
#[tokio::main]
async fn main() -> Result<()> {
    tokio::time::timeout(Duration::from_secs(30), qualify()).await?
}
#[allow(clippy::too_many_lines)] // Keep setup, protocol assertions and teardown in one fixture.
async fn qualify() -> Result<()> {
    let root = PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?);
    if !root.starts_with(std::path::PathBuf::from(std::env::var("RUSTMAN_WORK_DIR")?).canonicalize()?) {
        return Err("Isolated volume root required".into());
    }
    let directory = root.join(format!("modbus-reply-shapes-{}", std::process::id()));
    std::fs::create_dir(&directory)?;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    let received = Arc::new(AtomicUsize::new(0));
    let service = MalformedPeer(received.clone());
    let (stop, stopped) = tokio::sync::oneshot::channel();
    let task = tokio::spawn(async move {
        Server::new(listener)
            .serve_until(
                &move |stream, _| {
                    let service = service.clone();
                    async move { Ok(Some((service, stream))) }
                },
                |_| {},
                async {
                    let _ = stopped.await;
                },
            )
            .await
    });
    // Convenience Reader/Writer assertions are observed, not patched or claimed safe.
    // Each panic is confined to this reproducer task, never the product adapter.
    for write_ack in [false, true] {
        let result = tokio::spawn(async move {
            let mut peer = tokio_modbus::client::tcp::connect_slave(address, Slave(1))
                .await
                .unwrap();
            if write_ack {
                peer.write_multiple_registers(0, &[1])
                    .await
                    .unwrap()
                    .unwrap();
            } else {
                peer.read_holding_registers(0, 1).await.unwrap().unwrap();
            }
        })
        .await;
        assert!(
            result.is_err_and(|error| error.is_panic()),
            "Expected pinned upstream dev assertion"
        );
    }
    for request in [
        read("holding:0", 1),
        read("holding:1", 2),
        read("input:0", 1),
        read("coil:0", 9),
        read("coil:1", 1),
        read("discrete:0", 9),
        write("holding:0", vec![DataValue::Unsigned(5)]),
        write("coil:0", vec![DataValue::Boolean(true)]),
    ] {
        let mut client = ModbusClient::connect(address, 1, Duration::from_secs(1)).await?;
        let result = client.execute(request).await;
        assert!(
            matches!(result, Err(RuntimeError::Connection(_))),
            "{result:?}"
        );
        let count = received.load(Ordering::SeqCst);
        assert!(matches!(
            client.execute(read("holding:10", 1)).await,
            Err(RuntimeError::Connection(_))
        ));
        assert_eq!(
            received.load(Ordering::SeqCst),
            count,
            "No retry on invalid reply"
        );
        client.disconnect().await?;
    }
    let mut client = ModbusClient::connect(address, 1, Duration::from_secs(1)).await?;
    for request in [
        read("holding:10", 0),
        read("holding:10", 126),
        read("holding:65535", 2),
        read("coil:0", 2001),
        write("holding:0", vec![]),
        write("holding:0", vec![DataValue::Unsigned(1); 124]),
        write("holding:65535", vec![DataValue::Unsigned(1); 2]),
        write("coil:0", vec![DataValue::Boolean(true); 1969]),
    ] {
        let count = received.load(Ordering::SeqCst);
        assert!(matches!(
            client.execute(request).await,
            Err(RuntimeError::Operation(_))
        ));
        assert_eq!(
            received.load(Ordering::SeqCst),
            count,
            "Invalid range must not reach peer"
        );
    }
    assert_eq!(
        client.execute(read("holding:10", 1)).await?.value,
        DataValue::List(vec![DataValue::Unsigned(7)])
    );
    // Upstream returns byte-padded bits; ordinary legal padding remains supported.
    assert_eq!(
        client.execute(read("coil:0", 1)).await?.value,
        DataValue::List(vec![DataValue::Boolean(true)])
    );
    client.disconnect().await?;
    stop.send(()).map_err(|()| "Server already stopped")?;
    task.await??;
    drop(tokio::net::TcpListener::bind(address).await?);
    std::fs::write(
        directory.join("result.txt"),
        "PASS: pinned upstream Reader/Writer assertions reproduced; typed public Client::call adapter rejects short/long registers/bits and mismatched write ACK, closes uncertain sessions without retry, rejects local count/address boundaries before wire, retains legal bit padding and session after local validation failure; server stopped and rebound\n",
    )?;
    println!("PASS: Modbus reply shapes {}", directory.display());
    Ok(())
}
