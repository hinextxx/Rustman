use tokio::sync::mpsc;

use rustman_protocol_api::{ConnectionState, ProtocolEvent, ProtocolKind, SessionId};

pub(crate) async fn emit_connection_state(
    events: &mpsc::Sender<ProtocolEvent>,
    session_id: SessionId,
    kind: ProtocolKind,
    state: ConnectionState,
) {
    let _ = events
        .send(ProtocolEvent::ConnectionStateChanged {
            session_id,
            kind,
            state,
        })
        .await;
}

pub(crate) fn try_emit_connection_state(
    events: &mpsc::Sender<ProtocolEvent>,
    session_id: SessionId,
    kind: ProtocolKind,
    state: ConnectionState,
) {
    let _ = events.try_send(ProtocolEvent::ConnectionStateChanged {
        session_id,
        kind,
        state,
    });
}
