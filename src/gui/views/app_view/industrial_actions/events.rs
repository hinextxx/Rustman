use super::*;

impl RustmanAppView {
    fn clear_industrial_status_error(&mut self, owner: IndustrialOwner, cx: &mut Context<Self>) {
        if self.industrial.status_errors[owner.index()].take()
            .is_some_and(|message| self.local_status_error.as_ref() == Some(&message)) {
            self.clear_local_status_error(cx);
        }
    }

    pub(in crate::gui::views::app_view) fn clear_industrial_logs(&mut self, owner: IndustrialOwner, cx: &mut Context<Self>) {
        self.industrial.logs[owner.index()].clear();
        cx.notify();
    }

    pub(in crate::gui::views::app_view) fn apply_industrial_event(
        &mut self,
        event: IndustrialEvent,
        cx: &mut Context<Self>,
    ) {
        if let IndustrialEvent::Scoped { owner, revision, event } = event {
            if self.industrial.runtime.accepts_event(owner, revision) {
                self.apply_industrial_event_owned(owner, *event, cx);
            }
        }
    }

    pub(in crate::gui::views::app_view) fn apply_industrial_event_owned(&mut self, owner: IndustrialOwner, event: IndustrialEvent, cx: &mut Context<Self>) {
        match event {
            IndustrialEvent::Scoped { .. } => return,
            IndustrialEvent::SimulationUnavailable { simulator_id, message, retryable } => {
                if self.industrial.simulator.as_ref().is_some_and(|s| s.id == simulator_id) {
                    self.local_services.simulation.snapshot = None;
                    self.local_services.industrial_points_table.update(cx, |table, cx| { table.delegate_mut().clear_live(); table.refresh(cx); });
                    self.local_services.simulation.refreshing = false;
                    self.local_services.simulation.unavailable = Some((message, retryable));
                    cx.notify();
                }
            }
            IndustrialEvent::SimulationSnapshot { simulator_id, snapshot } => {
                self.accept_simulation_snapshot(&simulator_id, snapshot, cx);
            }
            IndustrialEvent::SimulationControlled { simulator_id, result } => {
                if self.industrial.simulator.as_ref().is_some_and(|s| s.id == simulator_id) {
                    self.local_services.simulation.pending = false;
                    match result {
                        Ok(result) => {
                            self.accept_simulation_snapshot(&simulator_id, result.snapshot, cx);
                            if result.failures.is_empty() { self.set_local_toast_message("Simulation action applied", cx); }
                            else { self.set_local_error_message(result.failures.into_iter().map(|(id, error)| format!("{id}: {error}")).collect::<Vec<_>>().join("; "), cx); }
                        }
                        Err(error) => self.set_local_error_message(error, cx),
                    }
                }
            }
            IndustrialEvent::BackendStarted { path } => {
                self.industrial.backend_ready = true;
                self.push_industrial_log(owner,
                    "Backend",
                    "Started pure Rust industrial backend",
                    Some(path.display().to_string()),
                );
            }
            IndustrialEvent::SimulatorStarted(simulator) => {
                self.clear_industrial_status_error(owner, cx);
                self.local_services.simulation.unavailable = None;
                self.local_services.simulation.refreshing = false;
                self.local_services.simulation.snapshot = None;
                self.local_services.simulation.pending = false;
                self.industrial.service_pending = false;
                let label = industrial_protocol_label(&simulator.protocol);
                self.push_industrial_log(owner,
                    "Simulator",
                    format!("Started local {label} simulator"),
                    Some(simulator.endpoint.authority()),
                );
                self.industrial.simulator = Some(simulator);
                self.set_local_toast_message(format!("Local {label} simulator started"), cx);
            }
            IndustrialEvent::SimulatorStopped { protocol } => {
                self.clear_industrial_status_error(owner, cx);
                self.local_services.simulation.unavailable = None;
                self.local_services.simulation.refreshing = false;
                self.local_services.simulation.snapshot = None;
                self.local_services.simulation.pending = false;
                self.local_services.industrial_points_table.update(cx, |table, cx| { table.delegate_mut().clear_live(); table.refresh(cx); });
                self.industrial.service_pending = false;
                self.industrial.simulator = None;
                let label = industrial_protocol_label(&protocol);
                self.push_industrial_log(owner,
                    "Simulator",
                    format!("Stopped local {label} simulator"),
                    None,
                );
                self.set_local_toast_message(format!("Local {label} simulator stopped"), cx);
            }
            IndustrialEvent::ConnectionChanged {
                protocol,
                connected,
            } => {
                self.clear_industrial_status_error(owner, cx);
                if let Some(result) = &mut self.industrial.last_result { result.retained = true; }
                self.industrial.operation_pending = false;
                self.industrial.monitor.update(cx, |view, cx| {
                    view.connection(connected && protocol == ProtocolId::OpcUa, cx)
                });
                self.industrial.connected = connected;
                self.industrial.connected_protocol = connected.then_some(protocol.clone());
                self.industrial.points.update(cx, |view, cx| {
                    view.connection(connected.then_some(protocol.clone()), cx)
                });
                self.industrial.iec104.update(cx, |view, cx| {
                    view.connection(connected && protocol == ProtocolId::Iec104, cx)
                });
                self.industrial.bacnet.update(cx, |view, cx| {
                    view.connection(connected && protocol == ProtocolId::BacnetIp, cx)
                });
                let label = industrial_protocol_label(&protocol);
                self.push_industrial_log(owner,
                    "Connection",
                    if connected {
                        format!("Connected to {label} endpoint")
                    } else {
                        format!("Disconnected from {label} endpoint")
                    },
                    None,
                );
                self.set_local_toast_message(
                    if connected {
                        format!("{label} connected")
                    } else {
                        format!("{label} disconnected")
                    },
                    cx,
                );
            }
            IndustrialEvent::OperationStarted { description } => {
                if let Some(result) = &mut self.industrial.last_result { result.retained = true; }
                self.push_industrial_log(owner, "Operation", description, None);
            }
            IndustrialEvent::OperationCompleted {
                monitor_generation,
                description,
                value,
                diagnostics,
            } => {
                self.industrial.operation_pending = false;
                self.industrial.monitor.update(cx, |view, cx| {
                    if view.accepts(monitor_generation) {
                        view.result(&value, cx);
                    }
                });
                let value_text = industrial_value_text(&value);
                let detail = diagnostics_text(&diagnostics)
                    .map(|diagnostics| format!("{value_text}\n\n{diagnostics}"))
                    .or_else(|| Some(value_text.clone()));
                self.clear_industrial_status_error(owner, cx);
                self.industrial.last_result = Some(super::industrial::workspace::IndustrialOperationResult {
                    description: description.clone(), value: value_text, retained: false,
                });
                self.push_industrial_log(owner, "Result", description, detail);
            }
            IndustrialEvent::PointConnection { run_id, protocol, connected } => {
                self.industrial.connected = connected;
                self.industrial.connected_protocol = connected.then_some(protocol.clone());
                self.industrial.points.update(cx, |view, cx| view.read_connection(&run_id, connected.then_some(protocol), cx));
                self.push_industrial_log(owner, "Acquisition", if connected { "Point session reconnected" } else { "Point session disconnected; retained values are stale" }, None);
            }
            IndustrialEvent::PointRecovery { run_id, status, message } => {
                self.push_industrial_log(owner, "Acquisition", message.clone(), None);
                self.industrial.points.update(cx, |view, cx| view.read_recovery(&run_id, status, message, cx));
            }
            IndustrialEvent::PointValues {
                run_id,
                list_id,
                samples,
                finished,
            } => {
                self.industrial.points.update(cx, |view, cx| {
                    view.result(&run_id, &list_id, samples, finished, cx)
                });
            }
            IndustrialEvent::Iec104Workspace { run_id, result } => {
                self.industrial
                    .iec104
                    .update(cx, |view, cx| view.result(&run_id, result, cx));
            }
            IndustrialEvent::BacnetWorkspace { run_id, result } => {
                self.industrial
                    .bacnet
                    .update(cx, |view, cx| view.result(&run_id, result, cx));
                return;
            }
            IndustrialEvent::BatchWriteProgress { run_id, report } => {
                self.apply_batch_report(&run_id, report, cx);
            }
            IndustrialEvent::PointWriteFinished { run_id, message } => {
                if !self.industrial
                    .points
                    .update(cx, |view, cx| view.write_result(&run_id, &message, cx))
                {
                    return;
                }
                self.industrial.operation_pending = false;
                self.push_industrial_log(owner, "Write", message.clone(), None);
                self.set_local_toast_message(message, cx);
            }
            IndustrialEvent::MonitorRecovery { status, message } => {
                self.industrial.operation_pending = matches!(status.phase, rustman_iot_application::MonitorRecoveryPhase::Waiting { .. } | rustman_iot_application::MonitorRecoveryPhase::Restoring);
                self.push_industrial_log(owner, "Monitoring", message.clone(), None);
                self.industrial.monitor.update(cx, |view, cx| view.recovery(status, message, cx));
            }
            IndustrialEvent::MonitorGroupFailed { generation, name, message } => {
                self.industrial.monitor.update(cx, |view, cx| {
                    if view.accepts(Some(generation)) { view.group_failed(name, message, cx); }
                });
            }
            IndustrialEvent::MonitorSession { generation } => {
                self.industrial
                    .monitor
                    .update(cx, |view, _| view.session(generation));
                return;
            }
            IndustrialEvent::MonitorValues { generation, value } => {
                self.industrial.monitor.update(cx, |view, cx| {
                    if view.accepts(Some(generation)) {
                        view.values(&value, cx);
                    }
                });
                return;
            }
            IndustrialEvent::MonitorStopped { generation, name } => {
                self.industrial.monitor.update(cx, |view, cx| {
                    if view.accepts(Some(generation)) || self.industrial.connected_protocol.is_none() {
                        view.stopped(&name, cx);
                    }
                });
            }
            IndustrialEvent::SimulatorTraffic { simulator_id, event } => {
                if self.industrial.simulator.as_ref().is_none_or(|s| s.id != simulator_id) { return; }
                let source = simulator_event_source(&event.kind);
                let detail = simulator_event_detail(&event);
                let time = chrono::DateTime::from_timestamp_millis(
                    i64::try_from(event.timestamp_unix_ms).unwrap_or(i64::MAX),
                )
                .map(|timestamp| {
                    timestamp
                        .with_timezone(&chrono::Local)
                        .format("%H:%M:%S")
                        .to_string()
                })
                .unwrap_or_else(|| chrono::Local::now().format("%H:%M:%S").to_string());
                self.push_industrial_log_at(owner, time, source, event.summary, detail);
            }
            IndustrialEvent::Error { message } => {
                if owner == IndustrialOwner::Service {
                    self.industrial.service_pending = false;
                    self.push_industrial_log(owner, "Error", message.clone(), None);
                    self.set_local_error_message(message, cx);
                    self.industrial.status_errors[owner.index()] = self.local_status_error.clone();
                    cx.notify();
                    return;
                }
                self.industrial
                    .points
                    .update(cx, |view, cx| view.failure(&message, cx));
                self.industrial
                    .monitor
                    .update(cx, |view, cx| view.failure(&message, cx));
                self.industrial.operation_pending = false;
                if let Some(result) = &mut self.industrial.last_result { result.retained = true; }
                self.push_industrial_log(owner, "Error", message.clone(), None);
                self.set_local_error_message(message, cx);
                self.industrial.status_errors[owner.index()] = self.local_status_error.clone();
            }
        }
        self.industrial.log_scroll[owner.index()].scroll_to_bottom();
        cx.notify();
    }

    pub(in crate::gui::views::app_view) fn push_industrial_log(
        &mut self,
        owner: IndustrialOwner,
        source: impl Into<String>,
        message: impl Into<String>,
        detail: Option<String>,
    ) {
        self.push_industrial_log_at(owner,
            chrono::Local::now().format("%H:%M:%S").to_string(),
            source,
            message,
            detail,
        );
    }

    pub(in crate::gui::views::app_view) fn push_industrial_log_at(
        &mut self,
        owner: IndustrialOwner,
        time: String,
        source: impl Into<String>,
        message: impl Into<String>,
        detail: Option<String>,
    ) {
        super::industrial::logs::push(&mut self.industrial.logs[owner.index()], IndustrialLogEntry {
            time, source: source.into(), message: message.into(), detail,
        });
    }
}
