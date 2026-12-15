use super::*;

pub(super) fn mitsubishi_mc_profile_config(label: &str) -> Option<(&'static str, &'static str)> {
    match label {
        "QnU built-in · Binary 3E" => Some(("melsec:qnu", "3E")),
        "QnU QJ71E71-100 · Binary 4E" => Some(("melsec:qnu:qj71e71-100", "4E")),
        "QnUDV built-in · Binary 3E" => Some(("melsec:qnudv", "3E")),
        "QnUDV QJ71E71-100 · Binary 4E" => Some(("melsec:qnudv:qj71e71-100", "4E")),
        "iQ-F built-in · Binary 3E" => Some(("melsec:iq-f", "3E")),
        "iQ-R built-in · Binary 4E" => Some(("melsec:iq-r", "4E")),
        "iQ-R RJ71EN71 · Binary 4E" => Some(("melsec:iq-r:rj71en71", "4E")),
        "iQ-L built-in · Binary 4E" => Some(("melsec:iq-l", "4E")),
        "L CPU built-in · Binary 3E" => Some(("melsec:lcpu", "3E")),
        "L CPU LJ71E71-100 · Binary 4E" => Some(("melsec:lcpu:lj71e71-100", "4E")),
        _ => None,
    }
}

pub(super) fn mc_data_type_slug(label: &str) -> Option<&'static str> {
    match label {
        "Bool" => Some("bool"),
        "UInt16" => Some("uint16"),
        "Int16" => Some("int16"),
        "UInt32" => Some("uint32"),
        "Int32" => Some("int32"),
        "UInt64" => Some("uint64"),
        "Int64" => Some("int64"),
        "Float32" => Some("float32"),
        "Float64" => Some("float64"),
        "Bytes" => Some("bytes"),
        _ => None,
    }
}

pub(super) fn mitsubishi_mc_target(address: &str) -> Result<String, String> {
    let address = address.trim();
    if address.is_empty() {
        Err("Mitsubishi MC device address cannot be empty".into())
    } else {
        // The selected OSS SLMP profile owns device syntax and range validation.
        Ok(address.to_string())
    }
}

pub(super) fn parse_mitsubishi_mc_value(input: &str, data_type: &str) -> Result<DataValue, String> {
    parse_typed_plc_value("Mitsubishi MC", input, data_type, true)
}

pub(super) fn parse_mc_route<T>(label: &str, value: &str) -> Result<T, String>
where
    T: TryFrom<u64>,
{
    let value = value.trim();
    let parsed = value.strip_prefix("0x").map_or_else(
        || value.parse::<u64>(),
        |value| u64::from_str_radix(value, 16),
    );
    parsed
        .map_err(|_| format!("Mitsubishi MC {label} must be decimal or hexadecimal"))?
        .try_into()
        .map_err(|_| format!("Mitsubishi MC {label} is out of range"))
}

impl RustmanAppView {
    pub(in crate::gui::views::app_view) fn toggle_mitsubishi_mc_connection(
        &mut self,
        cx: &mut Context<Self>,
    ) {
        if !self.ensure_point_cells_finished(cx) { return; }
        if self.industrial.operation_pending {
            return;
        }
        let connected = self.industrial.connected_protocol == Some(ProtocolId::MitsubishiMc);
        if self.industrial.connected && !connected {
            self.set_local_error_message("Disconnect the active industrial session first", cx);
            return;
        }
        let command = if connected {
            IndustrialCommand::Disconnect
        } else {
            let host = self
                .industrial
                .mc_host_input
                .read(cx)
                .value()
                .trim()
                .to_string();
            if host.is_empty() {
                self.set_local_error_message("Mitsubishi MC host cannot be empty", cx);
                return;
            }
            let port = match parsed_u16(
                "Mitsubishi MC port",
                &self.industrial.mc_port_input.read(cx).value(),
            ) {
                Ok(port) if port > 0 => port,
                _ => {
                    self.set_local_error_message(
                        "Mitsubishi MC port must be between 1 and 65535",
                        cx,
                    );
                    return;
                }
            };
            let profile_label = self
                .industrial
                .mc_profile_select
                .read(cx)
                .selected_value()
                .copied()
                .unwrap_or(MITSUBISHI_MC_PROFILES[0]);
            let Some((plc_profile, frame)) = mitsubishi_mc_profile_config(profile_label) else {
                self.set_local_error_message("Select a Mitsubishi MC PLC profile", cx);
                return;
            };
            let network = match parse_mc_route::<u8>(
                "network",
                &self.industrial.mc_network_input.read(cx).value(),
            ) {
                Ok(value) => value,
                Err(error) => {
                    self.set_local_error_message(error, cx);
                    return;
                }
            };
            let station = match parse_mc_route::<u8>(
                "station",
                &self.industrial.mc_station_input.read(cx).value(),
            ) {
                Ok(value) => value,
                Err(error) => {
                    self.set_local_error_message(error, cx);
                    return;
                }
            };
            let module_io = match parse_mc_route::<u16>(
                "module I/O",
                &self.industrial.mc_module_io_input.read(cx).value(),
            ) {
                Ok(value) => value,
                Err(error) => {
                    self.set_local_error_message(error, cx);
                    return;
                }
            };
            let multidrop = match parse_mc_route::<u8>(
                "multidrop",
                &self.industrial.mc_multidrop_input.read(cx).value(),
            ) {
                Ok(value) => value,
                Err(error) => {
                    self.set_local_error_message(error, cx);
                    return;
                }
            };
            let timeout_ms = match parsed_u64(
                "Mitsubishi MC timeout",
                &self.industrial.client_timeout(IndustrialMode::MitsubishiMc).read(cx).value(),
            ) {
                Ok(value) if value > 0 => value,
                _ => {
                    self.set_local_error_message(
                        "Mitsubishi MC timeout must be greater than zero",
                        cx,
                    );
                    return;
                }
            };
            IndustrialCommand::ConnectMitsubishiMc {
                host,
                port,
                plc_profile: plc_profile.into(),
                frame: frame.into(),
                network,
                station,
                module_io,
                multidrop,
                timeout: Duration::from_millis(timeout_ms),
            }
        };
        self.industrial.operation_pending = true;
        if let Err(error) = self.industrial.runtime.send(command) {
            self.industrial.operation_pending = false;
            self.set_local_error_message(error, cx);
        }
        cx.notify();
    }

    pub(in crate::gui::views::app_view) fn toggle_mitsubishi_mc_simulator(
        &mut self,
        cx: &mut Context<Self>,
    ) {
        if self.industrial.service_pending {
            return;
        }
        let command = if self.industrial.simulator.is_some() {
            IndustrialCommand::StopSimulator
        } else {
            let bind = self
                .industrial
                .mc_simulator_bind_input
                .read(cx)
                .value()
                .trim()
                .to_string();
            if bind.parse::<std::net::SocketAddr>().is_err() {
                self.set_local_error_message(
                    "Mitsubishi MC simulator bind must use an IP address and port",
                    cx,
                );
                return;
            }
            let memory_points = match parsed_u64(
                "Mitsubishi MC simulator memory points",
                &self.industrial.mc_simulator_memory_input.read(cx).value(),
            ) {
                Ok(value @ 1..=1_048_576) => value,
                _ => {
                    self.set_local_error_message(
                        "Mitsubishi MC simulator memory must be between 1 and 1048576 points",
                        cx,
                    );
                    return;
                }
            };
            let max_connections = match parsed_u64(
                "Mitsubishi MC simulator max connections",
                &self
                    .industrial
                    .mc_simulator_connections_input
                    .read(cx)
                    .value(),
            ) {
                Ok(value) if value > 0 => value,
                _ => {
                    self.set_local_error_message(
                        "Mitsubishi MC simulator max connections must be greater than zero",
                        cx,
                    );
                    return;
                }
            };
            let (devices, points) =
                match self.industrial_simulator_data(IndustrialMode::MitsubishiMc, cx) {
                    Ok(data) => data,
                    Err(error) => {
                        self.set_local_error_message(error, cx);
                        return;
                    }
                };
            IndustrialCommand::StartMitsubishiMcSimulator {
                bind,
                memory_points,
                max_connections,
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


    pub(in crate::gui::views::app_view) fn execute_mitsubishi_mc_operation(
        &mut self,
        cx: &mut Context<Self>,
    ) {
        if self.industrial.connected_protocol != Some(ProtocolId::MitsubishiMc) {
            self.set_local_error_message("Connect to a Mitsubishi MC endpoint first", cx);
            return;
        }
        if self.industrial.operation_pending {
            return;
        }
        let target = match mitsubishi_mc_target(&self.industrial.mc_address_input.read(cx).value())
        {
            Ok(target) => target,
            Err(error) => {
                self.set_local_error_message(error, cx);
                return;
            }
        };
        let data_type = self
            .industrial
            .mc_data_type_select
            .read(cx)
            .selected_value()
            .copied()
            .unwrap_or(MITSUBISHI_MC_DATA_TYPES[1]);
        let data_type_slug = mc_data_type_slug(data_type).unwrap_or("uint16").to_string();
        let command = match self.industrial.operation_mode {
            IndustrialOperationMode::Read => {
                let quantity = match self
                    .industrial
                    .mc_quantity_input
                    .read(cx)
                    .value()
                    .trim()
                    .parse::<u32>()
                {
                    Ok(value) if value > 0 => value,
                    _ => {
                        self.set_local_error_message(
                            "Mitsubishi MC read quantity must be greater than zero",
                            cx,
                        );
                        return;
                    }
                };
                IndustrialCommand::ReadMitsubishiMc {
                    target,
                    quantity,
                    data_type: data_type_slug,
                }
            }
            IndustrialOperationMode::Write => {
                let value = match parse_mitsubishi_mc_value(
                    &self.industrial.mc_value_input.read(cx).value(),
                    data_type,
                ) {
                    Ok(value) => value,
                    Err(error) => {
                        self.set_local_error_message(error, cx);
                        return;
                    }
                };
                IndustrialCommand::WriteMitsubishiMc {
                    target,
                    value,
                    data_type: data_type_slug,
                }
            }
        };
        self.industrial.operation_pending = true;
        if let Err(error) = self.industrial.runtime.send(command) {
            self.industrial.operation_pending = false;
            self.set_local_error_message(error, cx);
        }
        cx.notify();
    }
}
