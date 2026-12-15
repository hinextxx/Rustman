use super::*;
use point_lists::PointTask;
use rustman_iot_application::read_recovery::{ReadRecoveryPhase, READ_RECOVERY_ATTEMPTS};
use rustman_iot_client::ClientError;

impl PointTask {
    pub(super) fn cancelled(&self, state: &RuntimeState) -> bool {
        self.cancel.is_cancelled()
            || self.revision != state.revisions.current(IndustrialOwner::Client)
    }

    pub(super) async fn report(&self, events: &EventSender, detail: String) {
        let status = self.recovery.status();
        let message = match status.phase {
            ReadRecoveryPhase::Waiting { delay_ms } => format!(
                "Read recovery {}/{READ_RECOVERY_ATTEMPTS} in {}s. {detail}",
                status.attempts + 1,
                delay_ms / 1000
            ),
            ReadRecoveryPhase::Connecting => format!(
                "Reconnecting {}/{READ_RECOVERY_ATTEMPTS}; reads only.",
                status.attempts
            ),
            ReadRecoveryPhase::Recovered => {
                "TCP reconnected; retained values stay stale until read again.".into()
            }
            ReadRecoveryPhase::Exhausted => {
                format!("Read recovery exhausted; reconnect manually. {detail}")
            }
            _ => format!("Acquisition stopped; reconnect manually. {detail}"),
        };
        let _ = events
            .send(IndustrialEvent::PointRecovery {
                run_id: self.run_id.clone(),
                status,
                message,
            })
            .await;
    }
}

impl RuntimeState {
    pub(super) async fn close_point_session(&mut self, events: &EventSender, run_id: &str) {
        let session = self.session_id.take();
        if let Some(protocol) = self.session_protocol.take() {
            let _ = events
                .send(IndustrialEvent::PointConnection {
                    run_id: run_id.into(),
                    protocol,
                    connected: false,
                })
                .await;
        }
        if let Some(session_id) = session {
            let _ = self
                .worker_request(BackendCommand::Disconnect { session_id }, events)
                .await;
        }
    }

    pub(super) async fn restore_point_reads(&mut self, task: &mut PointTask, events: &EventSender) {
        task.due = None;
        if task.cancelled(self) || !task.recovery.begin_attempt() {
            return;
        }
        task.report(events, String::new()).await;
        let Some(mut options) = self.modbus_tcp_options.clone() else {
            task.recovery.interrupted(None);
            task.report(events, "The original TCP session no longer exists".into())
                .await;
            return;
        };
        // Bound a recovery attempt; use the original connection parameters, never edited UI drafts.
        options.timeout = options.timeout.min(Duration::from_secs(3));
        let result = self
            .worker_request(
                BackendCommand::Connect {
                    protocol: ProtocolId::ModbusTcp,
                    options,
                },
                events,
            )
            .await;
        if let Ok(BackendResult::Connected { session_id }) = &result {
            self.session_id = Some(session_id.clone());
            self.session_protocol = Some(ProtocolId::ModbusTcp);
        }
        // Stop/Disconnect may arrive while the ordered worker reply is being drained.
        if task.cancelled(self) {
            self.close_point_session(events, &task.run_id).await;
            return;
        }
        match result {
            Ok(BackendResult::Connected { .. })
                if task.poller.resume(std::time::Instant::now()) =>
            {
                let _ = events
                    .send(IndustrialEvent::PointConnection {
                        run_id: task.run_id.clone(),
                        protocol: ProtocolId::ModbusTcp,
                        connected: true,
                    })
                    .await;
                task.recovery.recovered();
                task.report(events, String::new()).await;
            }
            result => {
                let kind = match &result {
                    Err(ClientError::Backend { kind, .. }) => Some(kind),
                    _ => None,
                };
                task.due = task
                    .recovery
                    .interrupted(kind)
                    .map(|delay| tokio::time::Instant::now() + delay);
                task.report(
                    events,
                    result
                        .err()
                        .map_or_else(|| "Invalid recovery reply".into(), |e| e.to_string()),
                )
                .await;
            }
        }
    }
}
