//! Sequential, bounded UDP hosting; wire encoding and block transfers are upstream.
use crate::{process::ServerProcess, telemetry::Telemetry};
use coap_lite::{
    BlockHandler, BlockHandlerConfig, CoapOption, CoapRequest, MessageClass, Packet, RequestType,
    ResponseType,
    block_handler::{BlockValue, RequestCacheKey},
    option_value::OptionValueU16,
};
use rustman_simulator_api::{
    COAP_BODY_LIMIT, CoapServerConfig, SimulatorEndpoint, SimulatorError, TrafficDirection,
};
use std::{
    collections::BTreeMap,
    net::SocketAddr,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::net::UdpSocket;
use tokio_util::sync::CancellationToken;

const MAX_EXCHANGES: usize = 32;
const CACHE_TTL: Duration = Duration::from_secs(30);

#[derive(Clone)]
struct RuntimeResource {
    path: String,
    payload: Vec<u8>,
    content_format: u16,
    writable: bool,
}

#[derive(Clone)]
struct RuntimeConfig {
    resources: Vec<RuntimeResource>,
}

impl From<CoapServerConfig> for RuntimeConfig {
    fn from(config: CoapServerConfig) -> Self {
        Self {
            resources: config
                .resources
                .into_iter()
                .map(|resource| RuntimeResource {
                    path: resource.path,
                    payload: resource.payload.into_bytes(),
                    content_format: resource.content_format,
                    writable: resource.writable,
                })
                .collect(),
        }
    }
}

pub(crate) async fn spawn(
    bind: SocketAddr,
    config: CoapServerConfig,
    cancellation: CancellationToken,
    telemetry: Telemetry,
) -> Result<ServerProcess, SimulatorError> {
    config.validate()?;
    // Profile seeds stay inert text configuration; received values are exact runtime bytes.
    let mut config = RuntimeConfig::from(config);
    let socket = UdpSocket::bind(bind)
        .await
        .map_err(|e| SimulatorError::Bind(e.to_string()))?;
    let bound = socket
        .local_addr()
        .map_err(|e| SimulatorError::Bind(e.to_string()))?;
    let endpoints = config
        .resources
        .iter()
        .map(|r| {
            let mut uri = url::Url::parse(&format!("coap://{bound}"))
                .expect("socket address is a valid authority");
            uri.set_path(&r.path);
            SimulatorEndpoint {
                name: format!("/{}", r.path),
                uri: uri.into(),
            }
        })
        .collect();
    let socket = Arc::new(socket);
    let initial = config.clone();
    let (reset_tx, mut reset_rx) = tokio::sync::watch::channel(());
    let stop = cancellation.clone();
    let task = tokio::spawn(async move {
        let work = async {
            let mut caches: BTreeMap<
                RequestCacheKey<SocketAddr>,
                (Instant, BlockHandler<SocketAddr>),
            > = BTreeMap::new();
            let mut observer = ::coap::Observer::new();
            let mut registrations: BTreeMap<(SocketAddr, String), Instant> = BTreeMap::new();
            let seed_responder = Arc::new(UdpResponder {
                socket: socket.clone(),
                peer: bound,
            });
            seed_observer(&mut observer, &config, seed_responder.clone()).await;
            let mut timer = tokio::time::interval(Duration::from_secs(1));
            let mut bytes = [0_u8; 1501];
            loop {
                let (length, peer) = tokio::select! {
                    biased;
                    result = reset_rx.changed() => {
                        if result.is_err() { break; }
                        config = initial.clone();
                        caches.clear();
                        observer = ::coap::Observer::new();
                        registrations.clear();
                        seed_observer(&mut observer, &config, seed_responder.clone()).await;
                        continue;
                    }
                    _ = timer.tick() => {
                        let expired = registrations.iter().filter(|(_, started)| started.elapsed() > Duration::from_secs(120)).map(|(key, _)| key.clone()).collect::<Vec<_>>();
                        for (peer, path) in expired {
                            let mut request = coap_lite::CoapRequest::new();
                            request.source = Some(peer);
                            request.set_path(&path);
                            request.set_method(RequestType::Get);
                            request.set_observe_flag(coap_lite::ObserveOption::Deregister);
                            observer.request_handler(&mut request, Arc::new(UdpResponder { socket: socket.clone(), peer })).await;
                        }
                        registrations.retain(|(peer, path), _| observer.is_observing(peer, path));
                        observer.timer_handler().await;
                        continue;
                    }
                    result = socket.recv_from(&mut bytes) => result?,
                };
                if length == bytes.len() {
                    continue;
                }
                let Ok(packet) = Packet::from_bytes(&bytes[..length]) else {
                    continue;
                };
                let mut request = CoapRequest::from_packet(packet, peer);
                let responder = Arc::new(UdpResponder {
                    socket: socket.clone(),
                    peer,
                });
                if !matches!(request.message.header.code, MessageClass::Request(_)) {
                    observer.request_handler(&mut request, responder).await;
                    continue;
                }
                if request.response.is_none() {
                    continue;
                }
                let key = RequestCacheKey::from(&request);
                caches.retain(|_, (seen, _)| seen.elapsed() < CACHE_TTL);
                let oversized = [CoapOption::Block1, CoapOption::Block2]
                    .iter()
                    .any(|&option| {
                        request
                            .message
                            .get_first_option_as::<BlockValue>(option)
                            .is_some_and(|value| {
                                value.map_or(true, |block| {
                                    (usize::from(block.num) + 1)
                                        .checked_mul(block.size())
                                        .is_none_or(|end| end > COAP_BODY_LIMIT)
                                })
                            })
                    });
                if oversized
                    || request
                        .message
                        .options()
                        .map(|(_, v)| v.len())
                        .sum::<usize>()
                        > 32
                {
                    set_code(&mut request, ResponseType::BadOption);
                } else if !caches.contains_key(&key) && caches.len() >= MAX_EXCHANGES {
                    set_code(&mut request, ResponseType::ServiceUnavailable);
                } else if request.message.get_option(CoapOption::Observe).is_some() {
                    let path = request.get_path();
                    let key = (peer, path.clone());
                    let registering =
                        request.get_observe_flag() == Some(Ok(coap_lite::ObserveOption::Register));
                    if request.get_method() != &RequestType::Get
                        || request.get_observe_flag().is_some_and(|v| v.is_err())
                    {
                        set_code(&mut request, ResponseType::BadOption);
                    } else if registering
                        && !registrations.contains_key(&key)
                        && registrations.len() >= 32
                    {
                        set_code(&mut request, ResponseType::ServiceUnavailable);
                    } else if registering
                        && config
                            .resources
                            .iter()
                            .find(|r| r.path == path)
                            .is_some_and(|r| r.payload.len() > 1024)
                    {
                        set_code(&mut request, ResponseType::RequestEntityTooLarge);
                    } else {
                        let forward = observer.request_handler(&mut request, responder).await;
                        if observer.is_observing(&peer, &path) {
                            registrations.insert(key, Instant::now());
                        } else {
                            registrations.remove(&key);
                        }
                        if forward {
                            route(&mut request, &mut config);
                        }
                    }
                } else {
                    let (seen, blocks) = caches.entry(key).or_insert_with(|| {
                        (
                            Instant::now(),
                            BlockHandler::new(BlockHandlerConfig {
                                max_total_message_size: 1152,
                                cache_expiry_duration: CACHE_TTL,
                            }),
                        )
                    });
                    *seen = Instant::now();
                    match blocks.intercept_request(&mut request) {
                        Ok(false) => {
                            let path = request.get_path();
                            let writing = matches!(
                                request.get_method(),
                                RequestType::Put | RequestType::Post | RequestType::Delete
                            );
                            if writing
                                && registrations.keys().any(|(_, name)| name == &path)
                                && request.message.payload.len() > 1024
                            {
                                set_code(&mut request, ResponseType::RequestEntityTooLarge);
                            } else {
                                route(&mut request, &mut config);
                                if writing
                                    && request.response.as_ref().is_some_and(|r| {
                                        matches!(
                                            r.message.header.code,
                                            MessageClass::Response(
                                                ResponseType::Changed | ResponseType::Deleted
                                            )
                                        )
                                    })
                                {
                                    let mut notification = CoapRequest::new();
                                    notification.source = Some(peer);
                                    notification.set_method(RequestType::Put);
                                    notification.set_path(&path);
                                    notification.message.payload = config
                                        .resources
                                        .iter()
                                        .find(|r| r.path == path)
                                        .map(|r| r.payload.clone())
                                        .unwrap_or_default();
                                    observer.request_handler(&mut notification, responder).await;
                                }
                            }
                            if let Err(error) = blocks.intercept_response(&mut request) {
                                let _ = request.apply_from_error(error);
                            }
                        }
                        Ok(true) => {}
                        Err(error) => {
                            let _ = request.apply_from_error(error);
                        }
                    }
                }
                telemetry.record(
                    TrafficDirection::ClientToServer,
                    format!(
                        "CoAP {peer}: {:?} /{}",
                        request.get_method(),
                        request.get_path()
                    ),
                );
                if let Some(response) = request.response {
                    if let Ok(encoded) = response.message.to_bytes() {
                        socket.send_to(&encoded, peer).await?;
                        telemetry.record(
                            TrafficDirection::ServerToClient,
                            format!(
                                "CoAP {}: {} bytes",
                                response.message.header.code,
                                encoded.len()
                            ),
                        );
                    }
                }
            }
            Ok::<(), std::io::Error>(())
        };
        tokio::select! {
            biased;
            _ = stop.cancelled() => Ok(()),
            result = work => result.map_err(|e| SimulatorError::Runtime(e.to_string())),
        }
    });
    Ok(
        ServerProcess::task(bound, endpoints, task, cancellation).with_reset(move || {
            reset_tx
                .send(())
                .map_err(|_| SimulatorError::Runtime("CoAP service has stopped".into()))
        }),
    )
}

fn set_code(request: &mut CoapRequest<SocketAddr>, status: ResponseType) {
    if let Some(response) = &mut request.response {
        response.message.header.code = MessageClass::Response(status);
    }
}

fn route(request: &mut CoapRequest<SocketAddr>, config: &mut RuntimeConfig) {
    let path = request.get_path();
    let method = *request.get_method();
    let Some(resource) = config.resources.iter_mut().find(|r| r.path == path) else {
        set_code(request, ResponseType::NotFound);
        return;
    };
    let status = match method {
        RequestType::Get => ResponseType::Content,
        RequestType::Put | RequestType::Post if resource.writable => {
            if request.message.payload.len() > COAP_BODY_LIMIT {
                set_code(request, ResponseType::RequestEntityTooLarge);
                return;
            }
            if let Some(format) = request
                .message
                .get_first_option_as::<OptionValueU16>(CoapOption::ContentFormat)
            {
                match format {
                    Ok(format) => resource.content_format = format.0,
                    Err(_) => {
                        set_code(request, ResponseType::BadOption);
                        return;
                    }
                }
            }
            resource.payload = request.message.payload.clone();
            ResponseType::Changed
        }
        RequestType::Delete if resource.writable => {
            resource.payload.clear();
            ResponseType::Deleted
        }
        _ => ResponseType::MethodNotAllowed,
    };
    let response = request.response.as_mut().unwrap();
    response.message.header.code = MessageClass::Response(status);
    if status == ResponseType::Content {
        response.message.payload = resource.payload.clone();
        response.message.add_option_as(
            CoapOption::ContentFormat,
            OptionValueU16(resource.content_format),
        );
    }
}

struct UdpResponder {
    socket: Arc<UdpSocket>,
    peer: SocketAddr,
}
#[async_trait::async_trait]
impl ::coap::server::Responder for UdpResponder {
    async fn respond(&self, response: Vec<u8>) {
        let _ = self.socket.send_to(&response, self.peer).await;
    }
    fn address(&self) -> SocketAddr {
        self.peer
    }
}

async fn seed_observer(
    observer: &mut ::coap::Observer,
    config: &RuntimeConfig,
    responder: Arc<UdpResponder>,
) {
    for resource in &config.resources {
        let mut request = CoapRequest::new();
        request.set_method(RequestType::Put);
        request.set_path(&resource.path);
        request.message.payload = resource.payload.clone();
        observer
            .request_handler(&mut request, responder.clone())
            .await;
    }
}
