use std::collections::VecDeque;
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::mpsc;

use super::ProtocolEvent;

pub struct LocalHttpResponse {
    bytes: Vec<u8>,
    delay_before: Duration,
    hold_open: Duration,
}

impl LocalHttpResponse {
    pub fn json(body: impl AsRef<str>) -> Self {
        Self::new(
            "200 OK",
            &[("Content-Type", "application/json")],
            body.as_ref().as_bytes(),
        )
    }

    pub fn new(status: &str, headers: &[(&str, &str)], body: &[u8]) -> Self {
        let mut response = format!(
            "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n",
            body.len()
        );
        for (name, value) in headers {
            response.push_str(name);
            response.push_str(": ");
            response.push_str(value);
            response.push_str("\r\n");
        }
        response.push_str("\r\n");
        let mut bytes = response.into_bytes();
        bytes.extend_from_slice(body);
        Self {
            bytes,
            delay_before: Duration::ZERO,
            hold_open: Duration::ZERO,
        }
    }

    pub fn raw(bytes: impl Into<Vec<u8>>) -> Self {
        Self {
            bytes: bytes.into(),
            delay_before: Duration::ZERO,
            hold_open: Duration::ZERO,
        }
    }

    pub fn delay(mut self, duration: Duration) -> Self {
        self.delay_before = duration;
        self
    }

    pub fn hold_open(mut self, duration: Duration) -> Self {
        self.hold_open = duration;
        self
    }
}

pub struct LocalHttpServer {
    address: std::net::SocketAddr,
    task: tokio::task::JoinHandle<()>,
}

impl LocalHttpServer {
    pub async fn spawn(
        connection_limit: usize,
        responder: impl Fn(usize, &[u8]) -> LocalHttpResponse + Send + Sync + 'static,
    ) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind local HTTP test server");
        let address = listener.local_addr().expect("local HTTP server address");
        let responder = Arc::new(responder);
        let task = tokio::spawn(async move {
            for connection_index in 0..connection_limit {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let request = read_http_request(&mut stream).await;
                let response = responder(connection_index, &request);
                if !response.delay_before.is_zero() {
                    tokio::time::sleep(response.delay_before).await;
                }
                if stream.write_all(&response.bytes).await.is_ok() && !response.hold_open.is_zero()
                {
                    tokio::time::sleep(response.hold_open).await;
                }
            }
        });
        Self { address, task }
    }

    pub fn url(&self, path: &str) -> String {
        format!("http://{}{}", self.address, normalized_path(path))
    }

    pub async fn finish(self) {
        self.task.await.expect("local HTTP server task");
    }

    pub fn abort(self) {
        self.task.abort();
    }
}

pub struct ProtocolEventProbe {
    receiver: mpsc::Receiver<ProtocolEvent>,
    deferred: VecDeque<ProtocolEvent>,
}

impl ProtocolEventProbe {
    pub async fn matching(
        &mut self,
        description: &str,
        predicate: impl Fn(&ProtocolEvent) -> bool,
    ) -> ProtocolEvent {
        if let Some(index) = self.deferred.iter().position(&predicate) {
            return self
                .deferred
                .remove(index)
                .expect("deferred event index was just validated");
        }
        wait_for_event(
            &mut self.receiver,
            &mut self.deferred,
            description,
            predicate,
        )
        .await
    }
}

pub fn protocol_event_channel(
    capacity: usize,
) -> (mpsc::Sender<ProtocolEvent>, ProtocolEventProbe) {
    let (sender, receiver) = mpsc::channel(capacity);
    (
        sender,
        ProtocolEventProbe {
            receiver,
            deferred: VecDeque::new(),
        },
    )
}

async fn wait_for_event(
    receiver: &mut mpsc::Receiver<ProtocolEvent>,
    deferred: &mut VecDeque<ProtocolEvent>,
    description: &str,
    predicate: impl Fn(&ProtocolEvent) -> bool,
) -> ProtocolEvent {
    with_timeout(description, async {
        while let Some(event) = receiver.recv().await {
            if predicate(&event) {
                return event;
            }
            deferred.push_back(event);
        }
        panic!("event stream ended before {description}");
    })
    .await
}

async fn with_timeout<T>(description: &str, future: impl Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(3), future)
        .await
        .unwrap_or_else(|_| panic!("timed out waiting for {description}"))
}

async fn read_http_request(stream: &mut tokio::net::TcpStream) -> Vec<u8> {
    let mut request = Vec::new();
    let mut buffer = [0_u8; 4096];
    loop {
        let read = stream.read(&mut buffer).await.unwrap_or_default();
        if read == 0 {
            break;
        }
        request.extend_from_slice(&buffer[..read]);
        let Some(headers_end) = request.windows(4).position(|part| part == b"\r\n\r\n") else {
            continue;
        };
        let headers = String::from_utf8_lossy(&request[..headers_end]);
        let content_length = headers
            .lines()
            .find_map(|line| {
                line.to_ascii_lowercase()
                    .strip_prefix("content-length:")
                    .and_then(|value| value.trim().parse::<usize>().ok())
            })
            .unwrap_or_default();
        let is_chunked = headers.lines().any(|line| {
            line.to_ascii_lowercase()
                .strip_prefix("transfer-encoding:")
                .is_some_and(|value| value.split(',').any(|part| part.trim() == "chunked"))
        });
        let body = &request[headers_end + 4..];
        if (is_chunked && body.windows(5).any(|part| part == b"0\r\n\r\n"))
            || (!is_chunked && request.len() >= headers_end + 4 + content_length)
        {
            break;
        }
    }
    request
}

fn normalized_path(path: &str) -> String {
    if path.starts_with('/') {
        path.to_string()
    } else {
        format!("/{path}")
    }
}
