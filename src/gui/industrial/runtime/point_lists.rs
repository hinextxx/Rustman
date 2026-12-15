use super::*;
use rustman_iot_application::{PointList, PointPoller, PointSample};

pub(super) struct PointTask {
    pub run_id: String,
    pub poller: PointPoller,
    pub cancel: tokio_util::sync::CancellationToken,
    pub recovery: rustman_iot_application::read_recovery::ReadRecovery,
    pub due: Option<tokio::time::Instant>,
    pub revision: u64,
}

impl RuntimeState {
    pub(super) async fn write_point(
        &mut self,
        protocol: ProtocolId,
        run_id: String,
        preview: rustman_iot_application::PointWritePreview,
        cancel: tokio_util::sync::CancellationToken,
        events: &EventSender,
    ) {
        let result: Result<String, String> = async {
            if cancel.is_cancelled() {
                return Ok("Write canceled before dispatch; no write was sent.".into());
            }
            self.stop_points();
            if self.session_protocol.as_ref() != Some(&protocol) { return Err("Connect to the selected protocol first".into()); }
            let session_id = self.session_id.clone().ok_or("No industrial session")?;
            let write = self.request(BackendCommand::Execute { session_id: session_id.clone(), request: preview.write }).await;
            let write = match write {
                Ok(BackendResult::Operation(value)) => value,
                other => {
                    // A failed write may already have reached the peer. Never replay it.
                    let message = other.err().unwrap_or_else(|| "Invalid write response".into());
                    self.close_point_session(events, &run_id).await;
                    return Err(format!("Write failed; device state may be uncertain: {message}"));
                }
            };
            if let Some(request) = preview.read_back.filter(|_| !cancel.is_cancelled()) {
                match self.request(BackendCommand::Execute { session_id, request }).await {
                    Ok(BackendResult::Operation(read)) if rustman_iot_application::read_back_matches(&write.value, &read.value) =>
                        Ok("Write acknowledged; read-back matched. Physical actuation is not verified.".into()),
                    Ok(BackendResult::Operation(_)) => Ok("Write acknowledged; read-back MISMATCH. Inspect the device.".into()),
                    result => {
                        self.close_point_session(events, &run_id).await;
                        Ok(format!("Write acknowledged; read-back failed: {}", result.err().unwrap_or_else(|| "Invalid response".into())))
                    }
                }
            } else { Ok("Write acknowledged. Read-back and physical actuation are not verified.".into()) }
        }.await;
        let _ = events
            .send(IndustrialEvent::PointWriteFinished {
                run_id,
                message: result.unwrap_or_else(|e| e),
            })
            .await;
    }

    pub(super) fn start_points(
        &mut self,
        list: PointList,
        run_id: String,
        repeat: bool,
        cancel: tokio_util::sync::CancellationToken,
    ) -> Result<(), String> {
        if cancel.is_cancelled() {
            return Ok(());
        }
        if self.session_protocol.as_ref() != Some(&list.protocol) {
            return Err("Connect to this point list's protocol first".into());
        }
        self.stop_points();
        self.points = Some(PointTask {
            run_id,
            recovery: rustman_iot_application::read_recovery::ReadRecovery::new(
                self.point_recovery_enabled, repeat, &list.protocol),
            due: None,
            revision: self.client_revision,
            poller: PointPoller::new(list, repeat, std::time::Instant::now())?,
            cancel,
        });
        Ok(())
    }

    pub(super) fn stop_points(&mut self) {
        if let Some(task) = self.points.take() {
            task.cancel.cancel();
        }
    }

    pub(super) async fn poll_points(&mut self, events: &EventSender) {
        let Some(mut task) = self.points.take() else {
            return;
        };
        if task.cancelled(self) {
            return;
        }
        if let Some(due) = task.due {
            if due <= tokio::time::Instant::now() { self.restore_point_reads(&mut task, events).await; }
            if !task.cancelled(self) && (task.due.is_some() || !task.poller.finished) {
                self.points = Some(task);
            }
            return;
        }
        // Each snapshot includes all latest rows; slow presentation cannot grow a queue.
        if events.capacity() != events.max_capacity() {
            self.points = Some(task);
            return;
        }
        let Some(batch) = task.poller.next(std::time::Instant::now()) else {
            self.points = Some(task);
            return;
        };
        let mut fatal = false;
        let mut failure_kind = None;
        let result = match batch.request.clone() {
            Err(message) => Err(message),
            Ok(request) => {
                let Some(session_id) = self.session_id.clone() else {
                    return;
                };
                // Drain the current reply even after Stop; dropping JSON-lines requests desynchronizes IPC.
                let response = self
                    .worker_request(BackendCommand::Execute {
                        session_id,
                        request,
                    }, events)
                    .await;
                fatal = match &response {
                    Err(rustman_iot_client::ClientError::Backend { kind, .. }) => {
                        failure_kind = Some(kind.clone());
                        matches!(
                                kind,
                                rustman_iot_api::BackendFailureKind::Connection
                                    | rustman_iot_api::BackendFailureKind::TransientConnection
                                    | rustman_iot_api::BackendFailureKind::Timeout
                            )
                    }
                    Err(_) => true,
                    Ok(_) => false,
                };
                response
                    .map_err(|e| e.to_string())
                    .and_then(|response| match response {
                        BackendResult::Operation(response) => {
                            if serde_json::to_vec(&response.value)
                                .map_or(true, |v| v.len() > 65_536)
                            {
                                Err("Point value exceeds the 64 KiB live sample limit".into())
                            } else {
                                Ok(response.value)
                            }
                        }
                        _ => Err("Invalid point read result".into()),
                    })
            }
        };
        task.poller
            .complete(batch, &result, fatal, std::time::Instant::now());
        if fatal {
            task.poller.invalidate_samples("Connection interrupted; retained value is stale");
            if self.modbus_tcp_options.is_some() && !task.cancelled(self) {
                task.due = task.recovery.interrupted(failure_kind.as_ref())
                    .map(|delay| tokio::time::Instant::now() + delay);
            }
            task.report(events, result.as_ref().err().cloned().unwrap_or_default()).await;
        }
        if !task.cancelled(self) {
            let _ = events.try_send(IndustrialEvent::PointValues {
                run_id: task.run_id.clone(),
                list_id: task.poller.list.id.clone(),
                samples: task.poller.samples.clone(),
                finished: task.poller.finished && task.due.is_none(),
            });
        }
        if fatal {
            self.close_point_session(events, &task.run_id).await;
            if self.client.is_none() {
                task.due = None;
                task.recovery.interrupted(None);
                task.report(events, "Worker stopped; reconnect manually".into()).await;
            }
        }
        if !task.cancelled(self) && (!task.poller.finished || task.due.is_some()) {
            self.points = Some(task);
        }
    }
}

// Keep the event's concrete sample type discoverable without exposing GPUI to the runner.
pub(super) type PointSamples = BTreeMap<String, PointSample>;
