//! CoAP library adapter with connected-UDP peer isolation and bounded admission.
use ::coap::{
    client::{ClientTransport, CoAPClient},
    request::RequestBuilder,
};
use async_trait::async_trait;
use coap_lite::{block_handler::BlockValue, CoapOption, Packet, RequestType};
use rustman_protocol_api::{coap::*, ProtocolError};
use std::{
    io,
    net::SocketAddr,
    sync::atomic::{AtomicUsize, Ordering},
    time::{Duration, Instant},
};
use tokio::{net::UdpSocket, sync::watch};
use tokio_util::sync::CancellationToken;

#[derive(Clone)]
pub struct CoapClient(std::sync::Arc<Shared>);

struct Shared {
    admission: std::sync::Mutex<()>,
    runtime: tokio::runtime::Handle,
    stop: CancellationToken,
    tasks: tokio_util::task::TaskTracker,
    slots: std::sync::Arc<tokio::sync::Semaphore>,
}
impl Drop for Shared {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}
impl CoapClient {
    pub fn new(runtime: tokio::runtime::Handle) -> Self {
        Self(std::sync::Arc::new(Shared {
            admission: std::sync::Mutex::new(()),
            runtime,
            stop: CancellationToken::new(),
            tasks: tokio_util::task::TaskTracker::new(),
            slots: std::sync::Arc::new(tokio::sync::Semaphore::new(16)),
        }))
    }
}

struct Transport {
    socket: UdpSocket,
    cancellation: CancellationToken,
    frames: AtomicUsize,
    bytes: AtomicUsize,
    closed: watch::Sender<bool>,
    failure: std::sync::Arc<std::sync::Mutex<Option<String>>>,
}

impl Drop for Transport {
    fn drop(&mut self) {
        self.closed.send_replace(true);
    }
}

#[async_trait]
impl ClientTransport for Transport {
    async fn recv(&self, output: &mut [u8]) -> io::Result<(usize, Option<SocketAddr>)> {
        // One spare byte distinguishes an oversized datagram from a full buffer.
        let mut packet = [0_u8; 1501];
        let length = tokio::select! {
            biased;
            _ = self.cancellation.cancelled() => return Err(io::Error::new(io::ErrorKind::Interrupted, "CoAP exchange closed")),
            result = self.socket.recv(&mut packet) => result?,
        };
        if length > output.len()
            || length == packet.len()
            || self.frames.fetch_add(1, Ordering::Relaxed) >= 2048
            || self.bytes.fetch_add(length, Ordering::Relaxed) + length > MAX_COAP_BODY_BYTES * 4
        {
            *self.failure.lock().unwrap() = Some("CoAP receive budget exceeded".into());
            return Err(io::Error::other("CoAP receive budget exceeded"));
        }
        if let Err(error) = validate_packet(&packet[..length]) {
            *self.failure.lock().unwrap() = Some(error.to_string());
            return Err(error);
        }
        output[..length].copy_from_slice(&packet[..length]);
        Ok((length, Some(self.socket.peer_addr()?)))
    }

    async fn send(&self, bytes: &[u8]) -> io::Result<usize> {
        tokio::select! {
            biased;
            _ = self.cancellation.cancelled() => Err(io::Error::new(io::ErrorKind::Interrupted, "CoAP exchange closed")),
            result = self.socket.send(bytes) => result,
        }
    }
}

fn validate_packet(bytes: &[u8]) -> io::Result<()> {
    let packet = Packet::from_bytes(bytes).map_err(|error| io::Error::other(error.to_string()))?;
    if packet
        .options()
        .map(|(_, values)| values.len())
        .sum::<usize>()
        > MAX_COAP_OPTIONS
    {
        return Err(io::Error::other("Too many CoAP response options"));
    }
    if let Some(block) = packet.get_first_option_as::<BlockValue>(CoapOption::Block2) {
        let block = block.map_err(|error| io::Error::other(error.to_string()))?;
        let end = (usize::from(block.num) + 1).checked_mul(block.size());
        if end.is_none_or(|end| end > MAX_COAP_BODY_BYTES) {
            return Err(io::Error::other("CoAP block-wise response exceeds 64 KiB"));
        }
    }
    Ok(())
}

#[async_trait]
impl CoapTransport for CoapClient {
    async fn shutdown(&self) {
        {
            let _admission = self.0.admission.lock().unwrap();
            self.0.slots.close();
            self.0.stop.cancel();
            self.0.tasks.close();
        }
        self.0.tasks.wait().await;
    }
    async fn exchange(
        &self,
        request: CoapRequest,
        cancellation: CancellationToken,
    ) -> Result<CoapResponse, ProtocolError> {
        self.run(request, cancellation, None).await
    }
    async fn observe(
        &self,
        request: CoapRequest,
        cancellation: CancellationToken,
        notifications: tokio::sync::mpsc::Sender<CoapResponse>,
    ) -> Result<(), ProtocolError> {
        if request.method != CoapMethod::Get {
            return Err(ProtocolError::InvalidConfiguration(
                "Observe requires GET".into(),
            ));
        }
        self.run(request, cancellation, Some(notifications))
            .await
            .map(|_| ())
    }
}

impl CoapClient {
    async fn run(
        &self,
        request: CoapRequest,
        cancellation: CancellationToken,
        notifications: Option<tokio::sync::mpsc::Sender<CoapResponse>>,
    ) -> Result<CoapResponse, ProtocolError> {
        validate_request(&request)?;
        let (job, guard) = {
            let _admission = self.0.admission.lock().unwrap();
            let permit = self
                .0
                .slots
                .clone()
                .try_acquire_owned()
                .map_err(|_| ProtocolError::RuntimeBusy)?;
            let stop = self.0.stop.child_token();
            let guard = stop.clone().drop_guard();
            let job = self.0.tasks.spawn_on(
                async move {
                    let _permit = permit;
                    exchange(request, cancellation, stop, notifications).await
                },
                &self.0.runtime,
            );
            (job, guard)
        };
        let result = job
            .await
            .map_err(|_| ProtocolError::Transport("CoAP worker stopped unexpectedly".into()))?;
        drop(guard);
        result
    }
}

async fn exchange(
    request: CoapRequest,
    cancellation: CancellationToken,
    service_stop: CancellationToken,
    notifications: Option<tokio::sync::mpsc::Sender<CoapResponse>>,
) -> Result<CoapResponse, ProtocolError> {
    let url = validate_request(&request)?;
    let started = Instant::now();
    let deadline = tokio::time::Instant::now() + Duration::from_millis(request.timeout_ms);
    let work = async {
        let host = url
            .host_str()
            .unwrap()
            .trim_start_matches('[')
            .trim_end_matches(']');
        let peer = tokio::net::lookup_host((host, url.port().unwrap_or(5683)))
            .await?
            .next()
            .ok_or_else(|| io::Error::other("CoAP host resolved to no addresses"))?;
        if peer.ip().is_multicast() || peer.ip().is_unspecified() {
            return Err(io::Error::other(
                "Multicast and unspecified CoAP peers are not supported",
            ));
        }
        let socket = UdpSocket::bind(if peer.is_ipv4() {
            "0.0.0.0:0"
        } else {
            "[::]:0"
        })
        .await?;
        socket.connect(peer).await?;
        Ok::<_, io::Error>(socket)
    };
    let socket = tokio::select! {
        biased;
        _ = cancellation.cancelled() => return Err(ProtocolError::Transport("CoAP exchange cancelled".into())),
        _ = service_stop.cancelled() => return Err(ProtocolError::RuntimeUnavailable),
        result = tokio::time::timeout_at(deadline, work) => result.map_err(|_| ProtocolError::Transport("CoAP exchange timed out".into()))?.map_err(|e| ProtocolError::Transport(e.to_string()))?,
    };
    let mut response = exchange_connected(
        socket,
        request,
        &url,
        cancellation,
        service_stop,
        deadline,
        notifications,
    )
    .await
    .map_err(|e| ProtocolError::Transport(e.to_string()))?;
    response.elapsed_ms = started.elapsed().as_millis().min(u64::MAX as u128) as u64;
    Ok(response)
}

async fn exchange_connected(
    socket: UdpSocket,
    request: CoapRequest,
    url: &url::Url,
    cancellation: CancellationToken,
    service_stop: CancellationToken,
    deadline: tokio::time::Instant,
    notifications: Option<tokio::sync::mpsc::Sender<CoapResponse>>,
) -> io::Result<CoapResponse> {
    let transport_stop = CancellationToken::new();
    let guard = transport_stop.clone().drop_guard();
    let (closed, mut receiver) = watch::channel(false);
    let failure = std::sync::Arc::new(std::sync::Mutex::new(None));
    let mut client = CoAPClient::from_transport(Transport {
        socket,
        cancellation: transport_stop.clone(),
        frames: AtomicUsize::new(0),
        bytes: AtomicUsize::new(0),
        closed,
        failure: failure.clone(),
    });
    client.set_receive_timeout(Duration::from_millis(request.timeout_ms));
    let method = match request.method {
        CoapMethod::Get => RequestType::Get,
        CoapMethod::Post => RequestType::Post,
        CoapMethod::Put => RequestType::Put,
        CoapMethod::Delete => RequestType::Delete,
    };
    let mut wire = RequestBuilder::new("", method)
        .confirmable(request.confirmable)
        .data(Some(request.payload))
        .domain(url.host_str().unwrap().into())
        .build();
    // Decode each component independently so escaped '/' and '&' stay in one option.
    for segment in url
        .path()
        .trim_start_matches('/')
        .split('/')
        .filter(|s| !s.is_empty())
    {
        wire.message.add_option(
            CoapOption::UriPath,
            percent_encoding::percent_decode_str(segment).collect(),
        );
    }
    for query in url.query().into_iter().flat_map(|q| q.split('&')) {
        wire.message.add_option(
            CoapOption::UriQuery,
            percent_encoding::percent_decode_str(query).collect(),
        );
    }
    for (option, value) in [
        (CoapOption::ContentFormat, request.content_format),
        (CoapOption::Accept, request.accept),
    ] {
        if let Some(value) = value {
            wire.message
                .add_option_as(option, coap_lite::option_value::OptionValueU16(value));
        }
    }
    let result = tokio::select! {
        biased;
        _ = cancellation.cancelled() => Err(io::Error::other("CoAP exchange cancelled")),
        _ = service_stop.cancelled() => Err(io::Error::other("CoAP service closed")),
        _ = tokio::time::sleep_until(deadline) => Err(io::Error::other("CoAP exchange timed out")),
        result = async {
            if let Some(notifications) = notifications {
                observe(&client, wire, notifications).await
            } else { client.send(wire).await.map(|r| r.message) }
        } => result,
    };
    transport_stop.cancel();
    drop(client);
    let _ = receiver.wait_for(|closed| *closed).await;
    drop(guard);
    if let Some(message) = failure.lock().unwrap().take() {
        return Err(io::Error::other(message));
    }
    let message = result?;
    response(message)
}

fn response(message: Packet) -> io::Result<CoapResponse> {
    if message.payload.len() > MAX_COAP_BODY_BYTES {
        return Err(io::Error::other("CoAP response exceeds 64 KiB"));
    }
    Ok(CoapResponse {
        code: message.header.code.to_string(),
        options: message
            .options()
            .flat_map(|(key, values)| values.iter().map(move |v| (*key, v.clone())))
            .collect(),
        payload: message.payload,
        elapsed_ms: 0,
    })
}

struct ObservationStop(Option<tokio::sync::oneshot::Sender<::coap::client::ObserveMessage>>);
impl Drop for ObservationStop {
    fn drop(&mut self) {
        if let Some(sender) = self.0.take() {
            let _ = sender.send(::coap::client::ObserveMessage::Terminate);
        }
    }
}

async fn observe(
    client: &CoAPClient<Transport>,
    request: coap_lite::CoapRequest<SocketAddr>,
    output: tokio::sync::mpsc::Sender<CoapResponse>,
) -> io::Result<Packet> {
    let (error_tx, mut error_rx) = watch::channel(None);
    let started = Instant::now();
    let consumer = output.clone();
    let stop = client
        .observe_with(request, move |result| {
            let result = result.and_then(|packet| {
                if packet.get_option(CoapOption::Observe).is_none() {
                    return Err(io::Error::other(
                        "Server did not register the CoAP observation",
                    ));
                }
                let mut response = response(packet)?;
                response.elapsed_ms = started.elapsed().as_millis().min(u64::MAX as u128) as u64;
                output.try_send(response).map_err(|_| {
                    io::Error::other("CoAP observation consumer is closed or too slow")
                })
            });
            if let Err(error) = result {
                error_tx.send_replace(Some(error.to_string()));
            }
        })
        .await?;
    let _guard = ObservationStop(Some(stop));
    tokio::select! {
        _ = consumer.closed() => Err(io::Error::other("CoAP observation consumer closed")),
        error = error_rx.wait_for(|error| error.is_some()) => {
            Err(io::Error::other(error.ok().and_then(|e| e.clone()).unwrap_or_else(|| "CoAP observation stopped".into())))
        }
    }
}
