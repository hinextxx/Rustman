use super::*;

impl RustmanAppView {
    pub(in crate::gui::views::app_view) fn socket_state(&self, udp: bool) -> &SocketViewState {
        if udp {
            &self.realtime.udp
        } else {
            &self.realtime.tcp
        }
    }

    pub(in crate::gui::views::app_view) fn socket_state_mut(
        &mut self,
        udp: bool,
    ) -> &mut SocketViewState {
        if udp {
            &mut self.realtime.udp
        } else {
            &mut self.realtime.tcp
        }
    }

    pub(in crate::gui::views::app_view) fn toggle_socket(
        &mut self,
        udp: bool,
        cx: &mut Context<Self>,
    ) {
        let socket = self.socket_state(udp);
        let id = socket.id.clone();
        let disconnect = socket.state != ConnectionState::Disconnected;
        if disconnect && self.protocol.security_preparations.remove(&id).is_some() {
            let socket = self.socket_state_mut(udp);
            socket.state = ConnectionState::Disconnected;
            socket.status = "Connection preparation canceled".into();
            cx.notify();
            return;
        }
        let socket = self.socket_state(udp);
        let connected_address = String::new();
        let command = if disconnect {
            ProtocolCommand::Disconnect { session_id: id }
        } else {
            let variables = self
                .native_realtime_request(if udp {
                    RealtimeMode::Udp
                } else {
                    RealtimeMode::Tcp
                })
                .map(|request| request.definition.variables.as_slice())
                .unwrap_or_default();
            let mut draft = socket.draft(cx);
            if !udp {
                if socket.request_id.is_none() && draft.tls_profile.is_some() {
                    self.set_local_error_message("Create the request before resolving its TCP TLS profile", cx);
                    return;
                }
                draft.tls_profile = None;
            }
            let config = match prepare_socket_connection(
                &draft,
                udp,
                &self.environment_context(),
                variables,
            ) {
                Ok(config) => config,
                Err(error) => {
                    self.set_local_error_message(error.user_message(), cx);
                    return;
                }
            };
            if !udp {
                let request = socket.request_id.clone();
                let workspace = self.workspaces.identity();
                let context = self.network_context(request.as_deref());
                let (url, address) = match &config {
                    ProtocolConfig::Tcp(c) => (format!("tcp://{}", c.address), c.address.clone()),
                    ProtocolConfig::TcpTls { socket, .. } => (format!("tcps://{}", socket.address), socket.address.clone()),
                    _ => unreachable!(),
                };
                self.realtime.tcp.state = ConnectionState::Connecting;
                self.realtime.tcp.status = "Preparing TCP transport...".into();
                self.prepare_network_security(id.clone(), request.clone(), (url, vec![]), context, cx, move |this, result, cx| {
                    if this.shutdown_pending || this.workspaces.frozen || this.workspaces.identity() != workspace
                        || this.realtime.tcp.id != id || this.realtime.tcp.request_id != request { return; }
                    let result = result.and_then(|security| {
                        let config = match config {
                            ProtocolConfig::TcpTls { socket, .. } => ProtocolConfig::TcpTls { socket, tls: security.transport.tls },
                            ProtocolConfig::Tcp(_) if security.transport.tls.is_some() => return Err("TLS profile requires tcps://host:port; plaintext fallback is forbidden".into()),
                            config => config,
                        };
                        this.protocol.sessions.send(ProtocolCommand::Connect { session_id: id, config }).map_err(|e| e.user_message())
                    });
                    if let Err(error) = result {
                        this.realtime.tcp.state = ConnectionState::Disconnected;
                        this.realtime.tcp.status = error.clone();
                        this.set_local_error_message(error, cx);
                    } else {
                        this.realtime.tcp.connected_address = address;
                        this.realtime.tcp.tx = 0; this.realtime.tcp.rx = 0;
                        this.realtime.tcp.stream_tools.update(cx, |view, cx| view.begin(cx));
                    }
                    cx.notify();
                });
                cx.notify();
                return;
            }
            ProtocolCommand::Connect {
                session_id: id,
                config,
            }
        };
        match self.protocol.sessions.send(command) {
            Ok(()) => {
                let socket = self.socket_state_mut(udp);
                socket.state = if disconnect {
                    ConnectionState::Disconnecting
                } else {
                    ConnectionState::Connecting
                };
                socket.status = socket_status(udp, socket.state).into();
                if !disconnect {
                    socket.connected_address = connected_address;
                    socket.tx = 0;
                    socket.rx = 0;
                    socket.stream_tools.update(cx, |view, cx| view.begin(cx));
                }
                cx.notify();
            }
            Err(error) => self.set_local_error_message(error.user_message(), cx),
        }
    }

    pub(in crate::gui::views::app_view) fn send_socket(
        &mut self,
        udp: bool,
        cx: &mut Context<Self>,
    ) {
        let socket = self.socket_state(udp);
        if socket.state != ConnectionState::Connected {
            self.toggle_socket(udp, cx);
            return;
        }
        if socket.pending.is_some() {
            if let Err(error) = self.protocol.sessions.cancel_current_execution(&socket.id) {
                self.set_local_error_message(error.user_message(), cx);
            }
            return;
        }
        let variables = self
            .native_realtime_request(if udp {
                RealtimeMode::Udp
            } else {
                RealtimeMode::Tcp
            })
            .map(|request| request.definition.variables.as_slice())
            .unwrap_or_default();
        let mut operation = match prepare_socket_operation(
            &socket.draft(cx),
            udp,
            &self.environment_context(),
            variables,
        ) {
            Ok(operation) => operation,
            Err(error) => {
                self.set_local_error_message(error.user_message(), cx);
                return;
            }
        };
        if !udp {
            if let Err(error) = socket.stream_tools.read(cx).apply_ending(&mut operation, socket.encoding(cx) == SocketEncoding::Text) {
                self.set_local_error_message(error, cx); return;
            }
        }
        let (payload, destination) = match &operation {
            ProtocolOperation::TcpSend { payload } => {
                (payload.clone(), socket.connected_address.clone())
            }
            ProtocolOperation::UdpSend {
                payload,
                destination,
            } => (payload.clone(), destination.clone()),
            _ => unreachable!(),
        };
        let execution_id = ExecutionId::new();
        let command = ProtocolCommand::Execute {
            session_id: socket.id.clone(),
            execution_id,
            operation,
        };
        match self.protocol.sessions.send(command) {
            Ok(()) => {
                self.socket_state_mut(udp).pending = Some((execution_id, payload, destination));
                self.socket_state_mut(udp).status = "Send queued locally; transmission is not confirmed yet".into();
                cx.notify();
            }
            Err(error) => self.set_local_error_message(error.user_message(), cx),
        }
    }

    pub(in crate::gui::views::app_view) fn apply_socket_event(
        &mut self,
        event: &ProtocolEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        let event = if let ProtocolEvent::ExecutionEvent { event, .. } = event {
            event.as_ref()
        } else {
            event
        };
        let id = match event {
            ProtocolEvent::ConnectionStateChanged { session_id, .. }
            | ProtocolEvent::MessageReceived { session_id, .. }
            | ProtocolEvent::OperationCompleted { session_id, .. }
            | ProtocolEvent::ExecutionFinished { session_id, .. } => Some(session_id),
            ProtocolEvent::Error { session_id, .. } => session_id.as_ref(),
            _ => None,
        };
        let Some(udp) = socket_event_owner(id, &self.realtime.tcp.id, &self.realtime.udp.id) else {
            return false;
        };
        let socket = self.socket_state_mut(udp);
        match event {
            ProtocolEvent::ConnectionStateChanged { state, .. } => {
                socket.state = *state;
                socket.status = socket_status(udp, *state).into();
                socket.append("System", socket.status.clone(), None);
                if *state == ConnectionState::Disconnected {
                    if socket.pending.take().is_some() {
                        socket.append("System", "Disconnected during send; delivery is unknown. No automatic replay.".into(), None);
                    }
                    socket.stream_tools.update(cx, |view, cx| view.end(cx));
                }
            }
            ProtocolEvent::MessageReceived {
                destination,
                payload,
                ..
            } => {
                socket.rx = socket.rx.saturating_add(payload.len() as u64);
                if !udp { socket.stream_tools.update(cx, |view, cx| view.feed(payload, cx)); }
                socket.append(
                    "RX",
                    format!(
                        "{} from {destination} ({} bytes)",
                        if udp { "Datagram" } else { "Stream fragment" },
                        payload.len()
                    ),
                    Some(payload.clone()),
                );
            }
            ProtocolEvent::OperationCompleted { description, .. } => {
                socket.status = description.clone();
                socket.append("System", description.clone(), None);
            }
            ProtocolEvent::ExecutionFinished {
                execution_id,
                outcome,
                ..
            } if socket
                .pending
                .as_ref()
                .is_some_and(|(id, _, _)| id == execution_id) =>
            {
                let (_, bytes, destination) =
                    socket.pending.take().expect("matched pending execution");
                match outcome {
                    ExecutionOutcome::Completed => {
                        socket.tx = socket.tx.saturating_add(bytes.len() as u64);
                        socket.status = "Transmitted locally; peer delivery is not acknowledged".into();
                        socket.append(
                            "TX",
                            format!(
                                "{} bytes to {destination}; {}",
                                bytes.len(),
                                if udp {
                                    "sent locally, delivery not acknowledged"
                                } else {
                                    "written to socket; peer delivery not acknowledged"
                                }
                            ),
                            Some(bytes),
                        );
                    }
                    ExecutionOutcome::Canceled => socket.append(
                        "System",
                        if udp {
                            "UDP send canceled"
                        } else {
                            "Send canceled; TCP may have sent a prefix and will close"
                        }
                        .into(),
                        None,
                    ),
                    ExecutionOutcome::Failed(message) => {
                        socket.status = message.clone();
                        socket.append("Error", message.clone(), None);
                        self.set_local_error_message(message.clone(), cx);
                    }
                }
            }
            ProtocolEvent::Error {
                message,
                affects_connection,
                ..
            } => {
                socket.append("Error", message.clone(), None);
                if *affects_connection {
                    socket.state = ConnectionState::Disconnected;
                    socket.stream_tools.update(cx, |view, cx| view.end(cx));
                    socket.pending = None;
                }
                socket.status = message.clone();
                self.set_local_error_message(message.clone(), cx);
            }
            _ => {}
        }
        cx.notify();
        true
    }
}

fn socket_event_owner(id: Option<&SessionId>, tcp: &SessionId, udp: &SessionId) -> Option<bool> {
    match id {
        Some(id) if id == tcp => Some(false),
        Some(id) if id == udp => Some(true),
        _ => None,
    }
}
