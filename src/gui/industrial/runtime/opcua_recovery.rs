use super::*;
use rustman_iot_api::BackendFailureKind;
use rustman_iot_application::MonitorRecovery;
use rustman_iot_client::ClientError;
use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc,
};

#[derive(Default)]
pub(super) struct Recovery {
    pub policy: MonitorRecovery,
    pub options: Option<ConnectionOptions>,
    pub due: Option<tokio::time::Instant>,
    pub revision: Arc<AtomicU64>,
}

impl Recovery {
    pub fn invalidate(&self) {
        self.revision.fetch_add(1, Ordering::SeqCst);
    }
    pub fn reset(&mut self) {
        self.invalidate();
        self.policy.reset_session();
        self.options = None;
        self.due = None;
    }
}

pub(super) fn interrupts(command: &IndustrialCommand) -> bool {
    matches!(
        command,
        IndustrialCommand::Disconnect
            | IndustrialCommand::ConfigureMonitorRecovery(false)
            | IndustrialCommand::InspectOpcUa {
                request: OperationRequest {
                    operation: OperationKind::Unsubscribe,
                    ..
                }
            }
    )
}

impl RuntimeState {
    pub(super) async fn recovery_status(
        &self,
        events: &EventSender,
        message: impl Into<String>,
    ) {
        let _ = events
            .send(IndustrialEvent::MonitorRecovery {
                status: self.recovery.policy.status(),
                message: message.into(),
            })
            .await;
    }

    // An IPC deadline is a terminal worker failure, never grounds to retry a
    // possibly unfinished request on the same ordered channel.
    pub(super) async fn worker_request(
        &mut self,
        command: BackendCommand,
        events: &EventSender,
    ) -> Result<BackendResult, ClientError> {
        let client = self.client.as_mut().ok_or(ClientError::Closed)?;
        let result = tokio::time::timeout(Duration::from_secs(20), client.request(command)).await;
        let failed_worker = !matches!(&result, Ok(Ok(_) | Err(ClientError::Backend { .. })));
        if failed_worker {
            if let Some(client) = self.client.take() {
                let _ = client.shutdown().await;
            }
            if let Some(protocol) = self.simulator_protocol.take() {
                self.simulator_id = None;
                self.simulator_event_polling = false;
                let _ = events
                    .send(IndustrialEvent::SimulatorStopped { protocol })
                    .await;
            }
        }
        result.unwrap_or(Err(ClientError::Closed))
    }

    pub(super) async fn monitor_fault(
        &mut self,
        error: ClientError,
        events: &EventSender,
    ) {
        let kind = match &error {
            ClientError::Backend { kind, .. } => Some(kind),
            _ => None,
        };
        self.recovery.due = self
            .recovery
            .policy
            .interrupted(kind)
            .map(|delay| tokio::time::Instant::now() + delay);
        // Keep only application definitions; never reuse remote IDs after loss.
        let _ = self.close_monitor_session(events).await;
        if self.client.is_none() {
            self.recovery.policy.interrupted(None);
            self.recovery.due = None;
        }
        self.recovery_status(
            events,
            format!("Monitoring interrupted; retained samples are stale. {error}"),
        )
        .await;
    }

    async fn close_monitor_session(
        &mut self,
        events: &EventSender,
    ) -> Result<(), ClientError> {
        self.monitor_groups.clear();
        let session = self.session_id.take();
        self.session_protocol = None;
        let _ = events
            .send(IndustrialEvent::ConnectionChanged {
                protocol: ProtocolId::OpcUa,
                connected: false,
            })
            .await;
        if let Some(session_id) = session {
            self.worker_request(BackendCommand::Disconnect { session_id }, events)
                .await?;
        }
        Ok(())
    }

    pub(super) async fn poll_opcua(&mut self, events: &EventSender) {
        if events.capacity() != events.max_capacity() {
            return;
        }
        let Some(session_id) = self.session_id.clone() else {
            return;
        };
        let request = OperationRequest {
            operation: OperationKind::Read,
            target: String::new(),
            quantity: None,
            value: None,
            options: BTreeMap::from([
                ("subscription".into(), DataValue::Boolean(true)),
                ("all_groups".into(), DataValue::Boolean(true)),
            ]),
        };
        match self
            .worker_request(
                BackendCommand::Execute {
                    session_id,
                    request,
                },
                events,
            )
            .await
        {
            Ok(BackendResult::Operation(response)) => {
                let _ = events.try_send(IndustrialEvent::MonitorValues {
                    generation: self.monitor_generation,
                    value: response.value,
                });
            }
            Err(error) => self.monitor_fault(error, events).await,
            _ => {
                self.monitor_fault(
                    ClientError::Backend {
                        kind: BackendFailureKind::Internal,
                        message: "Invalid monitoring snapshot".into(),
                    },
                    events,
                )
                .await
            }
        }
    }

    pub(super) async fn restore_monitors(&mut self, events: &EventSender) {
        self.recovery.due = None;
        if !self.recovery.policy.begin_attempt() {
            return;
        }
        let revision = self.recovery.revision.load(Ordering::SeqCst);
        self.recovery_status(
            events,
            "Reconnecting read-only monitoring; interruption is not recoverable history.",
        )
        .await;
        let result = self.restore_monitor_attempt(revision, events).await;
        if self.recovery.revision.load(Ordering::SeqCst) != revision {
            let _ = self.close_monitor_session(events).await;
            // The admitted Stop/Cancel/Disconnect command is processed before
            // the next timer. It removes intent before anything can be retried.
            self.recovery.due = self
                .recovery
                .policy
                .interrupted(Some(&BackendFailureKind::TransientConnection))
                .map(|delay| tokio::time::Instant::now() + delay);
            return;
        }
        if let Err(error) = result {
            self.monitor_fault(error, events).await;
        } else {
            self.recovery.policy.recovered();
            self.recovery_status(events, "Monitoring restored. Previous samples remain stale until fresh data arrives; a data gap occurred.").await;
        }
    }

    async fn restore_monitor_attempt(
        &mut self,
        revision: u64,
        events: &EventSender,
    ) -> Result<(), ClientError> {
        let cancelled = |state: &Self| state.recovery.revision.load(Ordering::SeqCst) != revision;
        let mut options = self.recovery.options.clone().ok_or(ClientError::Closed)?;
        options.timeout = options.timeout.min(Duration::from_secs(3));
        if cancelled(self) {
            return Err(ClientError::Closed);
        }
        let response = self
            .worker_request(
                BackendCommand::Connect {
                    protocol: ProtocolId::OpcUa,
                    options,
                },
                events,
            )
            .await?;
        let BackendResult::Connected { session_id } = response else {
            return Err(ClientError::Closed);
        };
        self.session_id = Some(session_id.clone());
        self.session_protocol = Some(ProtocolId::OpcUa);
        if cancelled(self) {
            return Err(ClientError::Closed);
        }
        self.monitor_generation = self
            .monitor_generation
            .checked_add(1)
            .ok_or(ClientError::Closed)?;
        let _ = events
            .send(IndustrialEvent::ConnectionChanged {
                protocol: ProtocolId::OpcUa,
                connected: true,
            })
            .await;
        let _ = events
            .send(IndustrialEvent::MonitorSession {
                generation: self.monitor_generation,
            })
            .await;
        for group in self.recovery.policy.definitions() {
            if cancelled(self) {
                return Err(ClientError::Closed);
            }
            let request = group.request(OperationKind::Subscribe);
            let result = self
                .worker_request(
                    BackendCommand::Execute {
                        session_id: session_id.clone(),
                        request,
                    },
                    events,
                )
                .await;
            if cancelled(self) {
                return Err(ClientError::Closed);
            }
            match result {
                Ok(BackendResult::Operation(response)) => {
                    self.monitor_groups.insert(group.name);
                    let _ = events
                        .send(IndustrialEvent::OperationCompleted {
                            monitor_generation: Some(self.monitor_generation),
                            description: "Restore OPC UA read-only group".into(),
                            value: response.value,
                            diagnostics: response.diagnostics,
                        })
                        .await;
                }
                Err(ClientError::Backend {
                    kind: BackendFailureKind::Operation | BackendFailureKind::InvalidRequest,
                    message,
                }) => {
                    self.recovery.policy.forget(&group.name);
                    let _ = events
                        .send(IndustrialEvent::MonitorGroupFailed {
                            generation: self.monitor_generation,
                            name: group.name,
                            message,
                        })
                        .await;
                }
                Err(error) => return Err(error),
                _ => return Err(ClientError::Closed),
            }
        }
        Ok(())
    }

    pub(super) async fn configure_monitor_recovery(
        &mut self,
        enabled: bool,
        events: &EventSender,
    ) {
        let was_pending = self.recovery.policy.pending();
        self.recovery.policy.configure(enabled);
        if !enabled {
            self.recovery.due = None;
        }
        if !enabled && was_pending {
            let _ = self.close_monitor_session(events).await;
            self.recovery.reset();
        }
        self.recovery_status(
            events,
            if enabled {
                "Automatic read-only recovery enabled for this app session; up to five attempts."
            } else {
                "Automatic recovery disabled. No further reconnect attempts will be made."
            },
        )
        .await;
    }
}
