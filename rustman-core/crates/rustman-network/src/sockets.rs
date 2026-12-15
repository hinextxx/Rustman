use std::{collections::HashMap, sync::Arc, time::Duration};

use async_trait::async_trait;
use rustman_protocol_api::*;
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::{TcpStream, UdpSocket},
    sync::mpsc,
};
use tokio_util::{sync::CancellationToken, task::AbortOnDropHandle};

use crate::state_events::emit_connection_state;

trait SocketIo: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> SocketIo for T {}
type SocketStream = Box<dyn SocketIo>;

enum Writer {
    Tcp(tokio::io::WriteHalf<SocketStream>),
    Udp(Arc<UdpSocket>),
}

struct SocketSession {
    writer: Writer,
    timeout: Duration,
    stop: CancellationToken,
    _reader: AbortOnDropHandle<()>,
}

#[derive(Default)]
pub struct SocketAdapter<const UDP: bool> {
    sessions: HashMap<SessionId, SocketSession>,
}

#[cfg(feature = "tcp")]
pub type TcpAdapter = SocketAdapter<false>;
#[cfg(feature = "udp")]
pub type UdpAdapter = SocketAdapter<true>;

fn transport(error: impl std::fmt::Display) -> ProtocolError {
    ProtocolError::Transport(error.to_string())
}

#[async_trait]
impl<const UDP: bool> ProtocolAdapter for SocketAdapter<UDP> {
    fn kind(&self) -> ProtocolKind {
        if UDP {
            ProtocolKind::Udp
        } else {
            ProtocolKind::Tcp
        }
    }

    fn validate_config(&self, config: &ProtocolConfig) -> Result<(), ProtocolError> {
        match config {
            ProtocolConfig::Tcp(config) if !UDP => {
                validate_socket_address(&config.address)?;
                validate_socket_timeout(config.timeout_ms)
            }
            #[cfg(feature = "tcp")]
            ProtocolConfig::TcpTls { socket, tls } if !UDP => {
                validate_socket_address(&socket.address)?;
                validate_socket_timeout(socket.timeout_ms)?;
                if let Some(tls) = tls {
                    if !matches_tls_scope(&tls.origin, &format!("tcps://{}", socket.address)) {
                        return Err(ProtocolError::InvalidConfiguration("TCP TLS profile scope mismatch".into()));
                    }
                    crate::http_tls::validate_tls_material(tls)?;
                }
                Ok(())
            }
            ProtocolConfig::Udp(config) if UDP => validate_socket_timeout(config.timeout_ms),
            _ => Err(ProtocolError::InvalidConfiguration(
                "Socket configuration mismatch".into(),
            )),
        }
    }

    fn validate_operation(&self, operation: &ProtocolOperation) -> Result<(), ProtocolError> {
        let (size, limit) = match operation {
            ProtocolOperation::TcpSend { payload } if !UDP => (payload.len(), MAX_TCP_SEND_BYTES),
            ProtocolOperation::UdpSend {
                destination,
                payload,
            } if UDP => {
                validate_socket_address(destination)?;
                (payload.len(), MAX_UDP_DATAGRAM_BYTES)
            }
            _ => {
                return Err(ProtocolError::InvalidConfiguration(
                    "Socket operation mismatch".into(),
                ))
            }
        };
        if size > limit {
            return Err(ProtocolError::InvalidConfiguration(format!(
                "Payload exceeds the {limit}-byte limit"
            )));
        }
        Ok(())
    }

    async fn connect(
        &mut self,
        id: SessionId,
        config: ProtocolConfig,
        events: mpsc::Sender<ProtocolEvent>,
    ) -> Result<(), ProtocolError> {
        self.validate_config(&config)?;
        if self.sessions.contains_key(&id) {
            return Err(ProtocolError::SessionAlreadyExists(id.as_str().into()));
        }
        let kind = self.kind();
        emit_connection_state(&events, id.clone(), kind, ConnectionState::Connecting).await;
        let stop = CancellationToken::new();
        let reader_stop = stop.clone();
        let reader_events = events.clone();
        let reader_id = id.clone();
        let (ready, start) = tokio::sync::oneshot::channel::<()>();
        let (writer, timeout, reader, local, peer) = match config {
            config @ (ProtocolConfig::Tcp(_) | ProtocolConfig::TcpTls { .. }) => {
                let (socket, timeout, local, peer) = connect_stream(config).await?;
                let destination = peer.clone();
                let (mut read, write) = tokio::io::split(socket);
                // A read is only a stream fragment; do not infer application message boundaries.
                let reader = tokio::spawn(async move {
                    if start.await.is_err() {
                        return;
                    }
                    let work = async {
                        let mut bytes = vec![0; 16 * 1024];
                        loop {
                            let count = read.read(&mut bytes).await?;
                            if count == 0 {
                                return Ok::<_, std::io::Error>(());
                            }
                            if reader_events
                                .send(ProtocolEvent::MessageReceived {
                                    session_id: reader_id.clone(),
                                    kind,
                                    destination: destination.clone(),
                                    payload: bytes[..count].to_vec(),
                                })
                                .await
                                .is_err()
                            {
                                return Ok(());
                            }
                        }
                    };
                    let result = tokio::select! { biased; _ = reader_stop.cancelled() => Ok(()), result = work => result };
                    finish_reader(&reader_events, reader_id, kind, result).await;
                });
                (Writer::Tcp(write), timeout, reader, local, peer)
            }
            ProtocolConfig::Udp(config) => {
                let socket = Arc::new(UdpSocket::bind(config.bind).await.map_err(transport)?);
                let local = socket.local_addr().map_err(transport)?;
                let read = socket.clone();
                let reader = tokio::spawn(async move {
                    if start.await.is_err() {
                        return;
                    }
                    let work = async {
                        // Large enough for every UDP datagram; never silently truncate a receive.
                        let mut bytes = vec![0; 65_535];
                        loop {
                            let (count, peer) = read.recv_from(&mut bytes).await?;
                            if reader_events
                                .send(ProtocolEvent::MessageReceived {
                                    session_id: reader_id.clone(),
                                    kind,
                                    destination: peer.to_string(),
                                    payload: bytes[..count].to_vec(),
                                })
                                .await
                                .is_err()
                            {
                                return Ok::<_, std::io::Error>(());
                            }
                        }
                    };
                    let result = tokio::select! { biased; _ = reader_stop.cancelled() => Ok(()), result = work => result };
                    finish_reader(&reader_events, reader_id, kind, result).await;
                });
                (
                    Writer::Udp(socket),
                    Duration::from_millis(config.timeout_ms.into()),
                    reader,
                    local,
                    "no peer handshake".into(),
                )
            }
            _ => unreachable!("configuration was validated"),
        };
        self.sessions.insert(
            id.clone(),
            SocketSession {
                writer,
                timeout,
                stop,
                _reader: AbortOnDropHandle::new(reader),
            },
        );
        emit_connection_state(&events, id.clone(), kind, ConnectionState::Connected).await;
        let _ = events
            .send(ProtocolEvent::OperationCompleted {
                session_id: id,
                kind,
                description: format!("Local {local}; remote {peer}"),
            })
            .await;
        let _ = ready.send(());
        Ok(())
    }

    async fn execute(
        &mut self,
        id: &SessionId,
        operation: ProtocolOperation,
        _: mpsc::Sender<ProtocolEvent>,
    ) -> Result<(), ProtocolError> {
        self.validate_operation(&operation)?;
        let session = self
            .sessions
            .get_mut(id)
            .ok_or_else(|| ProtocolError::SessionNotFound(id.as_str().into()))?;
        match (&mut session.writer, operation) {
            (Writer::Tcp(writer), ProtocolOperation::TcpSend { payload }) => {
                // Cancellation after a partial write makes retry ambiguous; close the stream.
                let guard = session.stop.clone().drop_guard();
                tokio::time::timeout(session.timeout, writer.write_all(&payload)).await
                    .map_err(|_| transport("TCP send timed out; the stream will close and some bytes may have been sent"))?.map_err(transport)?;
                guard.disarm();
            }
            (
                Writer::Udp(socket),
                ProtocolOperation::UdpSend {
                    destination,
                    payload,
                },
            ) => {
                tokio::time::timeout(session.timeout, socket.send_to(&payload, destination))
                    .await
                    .map_err(|_| transport("UDP send timed out"))?
                    .map_err(transport)?;
            }
            _ => unreachable!("operation was validated"),
        }
        Ok(())
    }

    async fn disconnect(
        &mut self,
        id: &SessionId,
        events: mpsc::Sender<ProtocolEvent>,
    ) -> Result<(), ProtocolError> {
        if let Some(session) = self.sessions.remove(id) {
            session.stop.cancel();
            drop(session);
        }
        emit_connection_state(
            &events,
            id.clone(),
            self.kind(),
            ConnectionState::Disconnected,
        )
        .await;
        Ok(())
    }

    async fn shutdown(&mut self, events: mpsc::Sender<ProtocolEvent>) -> Result<(), ProtocolError> {
        for id in self.sessions.keys().cloned().collect::<Vec<_>>() {
            self.disconnect(&id, events.clone()).await?;
        }
        Ok(())
    }
}

async fn finish_reader(
    events: &mpsc::Sender<ProtocolEvent>,
    id: SessionId,
    kind: ProtocolKind,
    result: std::io::Result<()>,
) {
    if let Err(error) = result {
        let _ = events
            .send(ProtocolEvent::Error {
                session_id: Some(id.clone()),
                kind: Some(kind),
                message: error.to_string(),
                affects_connection: true,
                will_retry: false,
            })
            .await;
    }
    emit_connection_state(events, id, kind, ConnectionState::Disconnected).await;
}

async fn connect_stream(config: ProtocolConfig) -> Result<(SocketStream, Duration, std::net::SocketAddr, String), ProtocolError> {
    let (config, secure) = match config {
        ProtocolConfig::Tcp(config) => (config, None),
        ProtocolConfig::TcpTls { socket, tls } => (socket, Some(tls)),
        _ => unreachable!(),
    };
    let timeout = Duration::from_millis(config.timeout_ms.into());
    tokio::time::timeout(timeout, async move {
        let socket = TcpStream::connect(&config.address).await.map_err(transport)?;
        let local = socket.local_addr().map_err(transport)?;
        let peer = socket.peer_addr().map_err(transport)?.to_string();
        let stream: SocketStream = if let Some(tls) = secure {
            #[cfg(feature = "tcp")]
            {
                crate::install_tls_provider();
                let config_tls = match tls {
                    Some(tls) => crate::http_tls::rustls_client(&tls)?,
                    None => {
                        let mut roots = rustls::RootCertStore::empty();
                        roots.add_parsable_certificates(rustls_native_certs::load_native_certs().certs);
                        rustls::ClientConfig::builder().with_root_certificates(roots).with_no_client_auth()
                    }
                };
                let endpoint = url::Url::parse(&format!("tcps://{}", config.address)).map_err(transport)?;
                let host = match endpoint.host().ok_or_else(|| transport("TCP TLS host missing"))? {
                    url::Host::Domain(host) => host.to_owned(),
                    url::Host::Ipv4(ip) => ip.to_string(),
                    url::Host::Ipv6(ip) => ip.to_string(),
                };
                let server = rustls::pki_types::ServerName::try_from(host).map_err(transport)?;
                let connector = tokio_rustls::TlsConnector::from(Arc::new(config_tls));
                Box::new(connector.connect(server, socket).await.map_err(transport)?)
            }
            #[cfg(not(feature = "tcp"))]
            { let _ = tls; return Err(transport("TCP TLS support is not enabled")); }
        } else { Box::new(socket) };
        Ok((stream, timeout, local, peer))
    }).await.map_err(|_| transport("TCP connection or TLS handshake timed out; no plaintext fallback"))?
}
