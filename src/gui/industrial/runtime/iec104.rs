use super::*;
use rustman_iot_api::iec104::{Iec104Command, Iec104Snapshot};

pub(super) async fn connect(
    state: &mut RuntimeState,
    events: &EventSender,
    options: ConnectionOptions,
) -> Result<(), String> {
    if state.session_id.is_some() {
        return Err("Disconnect the active industrial session first".into());
    }
    state.ensure_protocol(&ProtocolId::Iec104)?;
    match state
        .request(BackendCommand::Connect {
            protocol: ProtocolId::Iec104,
            options,
        })
        .await?
    {
        BackendResult::Connected { session_id } => {
            state.session_id = Some(session_id);
            state.session_protocol = Some(ProtocolId::Iec104);
            let _ = events
                .send(IndustrialEvent::ConnectionChanged {
                    protocol: ProtocolId::Iec104,
                    connected: true,
                })
                .await;
            Ok(())
        }
        _ => Err("Invalid IEC 104 connection response".into()),
    }
}

pub(super) async fn execute(
    state: &mut RuntimeState,
    events: &EventSender,
    run_id: String,
    command: Iec104Command,
) {
    let result = async {
        if state.session_protocol != Some(ProtocolId::Iec104) {
            return Err("Connect to an IEC 104 station first".into());
        }
        let session_id = state
            .session_id
            .clone()
            .ok_or("IEC 104 session unavailable")?;
        match state
            .request(BackendCommand::Execute {
                session_id,
                request: command.request(),
            })
            .await?
        {
            BackendResult::Operation(reply) => Iec104Snapshot::from_value(&reply.value),
            _ => Err("Invalid IEC 104 workspace response".into()),
        }
    }
    .await;
    let inactive = result.as_ref().map_or(true, |s| !s.connected());
    let _ = events
        .send(IndustrialEvent::Iec104Workspace { run_id, result })
        .await;
    if inactive && state.session_protocol == Some(ProtocolId::Iec104) {
        // Dispose the dead session before allowing a fresh user-requested connection.
        let _ = state.disconnect(events).await;
    }
}
