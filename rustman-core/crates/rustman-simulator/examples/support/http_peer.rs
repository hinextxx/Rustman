//! Actual client/server route-selection acceptance; no unit-test harness.
use rustman_application::sessions::{network_sessions, NetworkSessionEvents, NetworkSessions};
use rustman_network::HttpAdapter;
use rustman_protocol_api::*;
use rustman_protocol_runtime::{spawn_protocol_runtime, AdapterRegistration};
use std::time::Duration;
type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
pub struct Peer {
    sessions: NetworkSessions,
    events: NetworkSessionEvents,
    id: SessionId,
}
impl Peer {
    pub async fn new() -> Result<Self> {
        let (runtime, events) =
            spawn_protocol_runtime(vec![AdapterRegistration::of::<HttpAdapter>()]);
        let (sessions, events) = network_sessions(runtime, events);
        let id = SessionId::new("http-condition-acceptance")?;
        sessions.send(ProtocolCommand::Connect {
            session_id: id.clone(),
            config: ProtocolConfig::Http(HttpConnectionConfig {
                tls: None,
                follow_redirects: false,
                timeout_ms: 2000,
                store_received_cookies: false,
                http_proxy: None,
                https_proxy: None,
                accept_invalid_certificates: false,
                accept_invalid_hostnames: false,
                max_response_bytes: 65536,
            }),
        })?;
        let mut peer = Self {
            sessions,
            events,
            id,
        };
        loop {
            if matches!(
                peer.next().await?,
                ProtocolEvent::ConnectionStateChanged {
                    state: ConnectionState::Connected,
                    ..
                }
            ) {
                break;
            }
        }
        Ok(peer)
    }
    async fn next(&mut self) -> Result<ProtocolEvent> {
        let event = tokio::time::timeout(Duration::from_secs(5), self.events.recv())
            .await?
            .ok_or("Event stream ended")?
            .into_payload();
        if let ProtocolEvent::Error { message, .. } = &event {
            return Err(message.clone().into());
        }
        Ok(event)
    }
    pub async fn get(
        &mut self,
        url: String,
        headers: Vec<(String, String)>,
    ) -> Result<(u16, Vec<u8>)> {
        self.request(HttpMethod::Get, url, headers, Vec::new())
            .await
    }
    pub async fn request(
        &mut self,
        method: HttpMethod,
        url: String,
        headers: Vec<(String, String)>,
        body: Vec<u8>,
    ) -> Result<(u16, Vec<u8>)> {
        let id = ExecutionId::new();
        self.sessions.send(ProtocolCommand::Execute {
            session_id: self.id.clone(),
            execution_id: id,
            operation: ProtocolOperation::HttpRequest {
                method,
                url,
                headers,
                body: HttpBodyPayload::Bytes(body),
            },
        })?;
        loop {
            if let ProtocolEvent::ResponseReceived {
                status_code, body, ..
            } = self.next().await?
            {
                return Ok((status_code, body));
            }
        }
    }
    pub async fn close(&mut self) -> Result<()> {
        self.sessions.send(ProtocolCommand::Disconnect {
            session_id: self.id.clone(),
        })?;
        loop {
            if matches!(
                self.next().await?,
                ProtocolEvent::ConnectionStateChanged {
                    state: ConnectionState::Disconnected,
                    ..
                }
            ) {
                return Ok(());
            }
        }
    }
}
