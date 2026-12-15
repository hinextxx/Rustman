use super::*;

impl RustmanAppView {
    pub(in crate::gui::views::app_view) fn toggle_industrial_simulator(&mut self, cx: &mut Context<Self>) {
        if self.industrial.service_pending {
            return;
        }
        let command = if self.industrial.simulator.is_some() {
            IndustrialCommand::StopSimulator
        } else {
            let bind = self
                .industrial
                .simulator_bind_input
                .read(cx)
                .value()
                .trim()
                .to_string();
            let serial = match self.modbus_serial_settings(true, cx) {
                Ok(value) => value,
                Err(error) => {
                    self.set_local_error_message(error, cx);
                    return;
                }
            };
            if serial.is_none() && bind.parse::<std::net::SocketAddr>().is_err() {
                self.set_local_error_message(
                    "Simulator bind must use an IP address and port, for example 127.0.0.1:0",
                    cx,
                );
                return;
            }
            let memory_size = match parsed_u64(
                "Simulator memory size",
                &self.industrial.simulator_memory_input.read(cx).value(),
            ) {
                Ok(size) if size > 0 => size,
                Ok(_) => {
                    self.set_local_error_message(
                        "Simulator memory size must be greater than zero",
                        cx,
                    );
                    return;
                }
                Err(error) => {
                    self.set_local_error_message(error, cx);
                    return;
                }
            };
            let response_delay_ms = match parsed_u64(
                "Simulator response delay",
                &self.industrial.simulator_delay_input.read(cx).value(),
            ) {
                Ok(value) => value,
                Err(error) => {
                    self.set_local_error_message(error, cx);
                    return;
                }
            };
            let reject_value = self
                .industrial
                .simulator_reject_input
                .read(cx)
                .value()
                .trim()
                .to_string();
            let reject_every = if reject_value.is_empty() {
                None
            } else {
                match parsed_u64("Simulator rejection interval", &reject_value) {
                    Ok(value) if value > 0 => Some(value),
                    Ok(_) => {
                        self.set_local_error_message(
                            "Simulator rejection interval must be greater than zero",
                            cx,
                        );
                        return;
                    }
                    Err(error) => {
                        self.set_local_error_message(error, cx);
                        return;
                    }
                }
            };
            let (devices, points) = match self.industrial_simulator_data(IndustrialMode::Modbus, cx)
            {
                Ok(data) => data,
                Err(error) => {
                    self.set_local_error_message(error, cx);
                    return;
                }
            };
            IndustrialCommand::StartModbusSimulator {
                serial,
                bind,
                memory_size,
                response_delay_ms,
                reject_every,
                devices,
                points,
            }
        };
        self.industrial.service_pending = true;
        if let Err(error) = self.industrial.runtime.send(command) {
            self.industrial.service_pending = false;
            self.set_local_error_message(error, cx);
        }
        cx.notify();
    }


    pub(in crate::gui::views::app_view) fn toggle_opcua_simulator(&mut self, cx: &mut Context<Self>) {
        if self.industrial.service_pending {
            return;
        }
        let command = if self.industrial.simulator.is_some() {
            IndustrialCommand::StopSimulator
        } else {
            let bind = self
                .industrial
                .opcua_simulator_bind_input
                .read(cx)
                .value()
                .trim()
                .to_string();
            if bind.parse::<std::net::SocketAddr>().is_err() {
                self.set_local_error_message(
                    "OPC UA simulator bind must use an IP address and port",
                    cx,
                );
                return;
            }
            let (devices, points) = match self.industrial_simulator_data(IndustrialMode::OpcUa, cx)
            {
                Ok(data) => data,
                Err(error) => {
                    self.set_local_error_message(error, cx);
                    return;
                }
            };
            IndustrialCommand::StartOpcUaSimulator {
                bind,
                endpoint_path: normalized_endpoint_path(
                    &self.industrial.opcua_simulator_path_input.read(cx).value(),
                ),
                devices,
                points,
            }
        };
        self.industrial.service_pending = true;
        if let Err(error) = self.industrial.runtime.send(command) {
            self.industrial.service_pending = false;
            self.set_local_error_message(error, cx);
        }
        cx.notify();
    }
}
