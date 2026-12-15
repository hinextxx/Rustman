//! Default-dev transport composition for isolated raw scenarios.
use rustman_application::{protocol::*, runner::scenario::streams::StreamSession};
use std::{net::SocketAddr, num::NonZeroUsize, sync::Arc};
pub(super) struct RawTransport;
#[async_trait::async_trait]
impl rustman_application::runner::raw::RawTransport for RawTransport {
    async fn resolve(&self, address: &str) -> Result<SocketAddr, ProtocolError> {
        tokio::net::lookup_host(address)
            .await
            .map_err(|e| ProtocolError::Transport(e.to_string()))?
            .next()
            .ok_or_else(|| ProtocolError::Transport("No resolved UDP peer".into()))
    }
    fn validate(
        &self,
        config: &ProtocolConfig,
        operation: &ProtocolOperation,
    ) -> Result<(), ProtocolError> {
        let adapter: Box<dyn ProtocolAdapter> = match config.kind() {
            ProtocolKind::Serial => Box::<rustman_network::SerialAdapter>::default(),
            ProtocolKind::Tcp => Box::<rustman_network::TcpAdapter>::default(),
            ProtocolKind::Udp => Box::<rustman_network::UdpAdapter>::default(),
            _ => {
                return Err(ProtocolError::InvalidConfiguration(
                    "Unsupported raw protocol".into(),
                ))
            }
        };
        adapter.validate_config(config)?;
        adapter.validate_operation(operation)
    }
    fn open(&self, kind: ProtocolKind) -> StreamSession {
        use rustman_protocol_runtime::{AdapterRegistration, RuntimeLimits};
        let adapter = match kind {
            ProtocolKind::Serial => AdapterRegistration::of::<rustman_network::SerialAdapter>(),
            ProtocolKind::Tcp => AdapterRegistration::of::<rustman_network::TcpAdapter>(),
            ProtocolKind::Udp => AdapterRegistration::of::<rustman_network::UdpAdapter>(),
            _ => unreachable!("validated raw protocol"),
        };
        let (commands, events) = rustman_protocol_runtime::spawn_with_limits(
            vec![adapter],
            RuntimeLimits {
                sessions: NonZeroUsize::new(1).unwrap(),
                commands_per_session: NonZeroUsize::new(1).unwrap(),
                events: NonZeroUsize::new(8).unwrap(),
            },
        );
        StreamSession {
            commands: Arc::new(commands),
            events: Box::new(events),
        }
    }
}
