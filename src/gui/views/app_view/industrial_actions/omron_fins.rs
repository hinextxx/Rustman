use super::*;

fn fins_area_slug(label: &str) -> Option<&'static str> {
    match label {
        "Data Memory" => Some("dm"),
        "Core I/O" => Some("cio"),
        "Work" => Some("work"),
        "Holding" => Some("holding"),
        "Auxiliary" => Some("auxiliary"),
        "Extended" => Some("em"),
        _ => None,
    }
}

fn fins_data_type_slug(label: &str) -> Option<&'static str> {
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

pub(super) fn omron_fins_target(
    area: &str,
    bank: &str,
    address: &str,
    bit: &str,
    data_type: &str,
) -> Result<String, String> {
    let area = fins_area_slug(area).ok_or_else(|| "Select an Omron FINS area".to_string())?;
    let data_type = fins_data_type_slug(data_type)
        .ok_or_else(|| "Select an Omron FINS data type".to_string())?;
    let address = address
        .trim()
        .parse::<u16>()
        .map_err(|_| "Omron FINS word address must be between 0 and 65535".to_string())?;
    let mut target = if area == "em" {
        let bank = bank.trim().trim_start_matches("0x");
        let parsed_bank = u8::from_str_radix(bank, 16)
            .map_err(|_| "Omron FINS EM bank must be hexadecimal from 0 to 1F".to_string())?;
        if parsed_bank > 0x1F {
            return Err("Omron FINS EM bank must be hexadecimal from 0 to 1F".into());
        }
        format!("em:{parsed_bank:X}:{address}:{data_type}")
    } else {
        format!("{area}:{address}:{data_type}")
    };
    if data_type == "bool" {
        let bit = bit
            .trim()
            .parse::<u8>()
            .map_err(|_| "Omron FINS bit offset must be between 0 and 15".to_string())?;
        if bit > 15 {
            return Err("Omron FINS bit offset must be between 0 and 15".into());
        }
        target.push_str(&format!(":{bit}"));
    }
    Ok(target)
}

pub(super) fn parse_omron_fins_value(input: &str, data_type: &str) -> Result<DataValue, String> {
    parse_typed_plc_value("Omron FINS", input, data_type, true)
}

fn parsed_fins_node(label: &str, value: &str) -> Result<u8, String> {
    match value.trim().parse::<u8>() {
        Ok(value) if value > 0 => Ok(value),
        _ => Err(format!("Omron FINS {label} must be between 1 and 255")),
    }
}

impl RustmanAppView {
    pub(in crate::gui::views::app_view) fn toggle_omron_fins_connection(
        &mut self,
        cx: &mut Context<Self>,
    ) {
        if !self.ensure_point_cells_finished(cx) { return; }
        if self.industrial.operation_pending {
            return;
        }
        let connected = self.industrial.connected_protocol == Some(ProtocolId::OmronFins);
        if self.industrial.connected && !connected {
            self.set_local_error_message("Disconnect the active industrial session first", cx);
            return;
        }
        let command = if connected {
            IndustrialCommand::Disconnect
        } else {
            let host = self
                .industrial
                .fins_host_input
                .read(cx)
                .value()
                .trim()
                .to_string();
            if host.is_empty() {
                self.set_local_error_message("Omron FINS host cannot be empty", cx);
                return;
            }
            let port = match parsed_u16(
                "Omron FINS port",
                &self.industrial.fins_port_input.read(cx).value(),
            ) {
                Ok(port) if port > 0 => port,
                _ => {
                    self.set_local_error_message("Omron FINS port must be between 1 and 65535", cx);
                    return;
                }
            };
            let source_node = match parsed_fins_node(
                "source node",
                &self.industrial.fins_source_node_input.read(cx).value(),
            ) {
                Ok(value) => value,
                Err(error) => {
                    self.set_local_error_message(error, cx);
                    return;
                }
            };
            let destination_node = match parsed_fins_node(
                "PLC node",
                &self.industrial.fins_destination_node_input.read(cx).value(),
            ) {
                Ok(value) => value,
                Err(error) => {
                    self.set_local_error_message(error, cx);
                    return;
                }
            };
            let unit = match self
                .industrial
                .fins_unit_input
                .read(cx)
                .value()
                .trim()
                .parse::<u8>()
            {
                Ok(value) => value,
                Err(_) => {
                    self.set_local_error_message("Omron FINS unit must be between 0 and 255", cx);
                    return;
                }
            };
            let word_order = self
                .industrial
                .fins_word_order_select
                .read(cx)
                .selected_value()
                .copied()
                .unwrap_or(OMRON_FINS_WORD_ORDERS[2])
                .to_string();
            let timeout_ms = match parsed_u64(
                "Omron FINS timeout",
                &self.industrial.client_timeout(IndustrialMode::OmronFins).read(cx).value(),
            ) {
                Ok(value) if value > 0 => value,
                _ => {
                    self.set_local_error_message(
                        "Omron FINS timeout must be greater than zero",
                        cx,
                    );
                    return;
                }
            };
            IndustrialCommand::ConnectOmronFins {
                host,
                port,
                source_node,
                destination_node,
                unit,
                word_order,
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

    pub(in crate::gui::views::app_view) fn toggle_omron_fins_simulator(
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
                .fins_simulator_bind_input
                .read(cx)
                .value()
                .trim()
                .to_string();
            if bind.parse::<std::net::SocketAddr>().is_err() {
                self.set_local_error_message(
                    "Omron FINS simulator bind must use an IP address and port",
                    cx,
                );
                return;
            }
            let memory_words = match parsed_u64(
                "Omron FINS simulator memory words",
                &self.industrial.fins_simulator_memory_input.read(cx).value(),
            ) {
                Ok(value @ 1..=65_536) => value,
                _ => {
                    self.set_local_error_message(
                        "Omron FINS simulator memory must be between 1 and 65536 words",
                        cx,
                    );
                    return;
                }
            };
            let max_connections = match parsed_u64(
                "Omron FINS simulator max connections",
                &self
                    .industrial
                    .fins_simulator_connections_input
                    .read(cx)
                    .value(),
            ) {
                Ok(value) if value > 0 => value,
                _ => {
                    self.set_local_error_message(
                        "Omron FINS simulator max connections must be greater than zero",
                        cx,
                    );
                    return;
                }
            };
            let server_node = match parsed_fins_node(
                "simulator server node",
                &self.industrial.fins_simulator_node_input.read(cx).value(),
            ) {
                Ok(value) => value,
                Err(error) => {
                    self.set_local_error_message(error, cx);
                    return;
                }
            };
            let (devices, points) =
                match self.industrial_simulator_data(IndustrialMode::OmronFins, cx) {
                    Ok(data) => data,
                    Err(error) => {
                        self.set_local_error_message(error, cx);
                        return;
                    }
                };
            IndustrialCommand::StartOmronFinsSimulator {
                bind,
                memory_words,
                max_connections,
                server_node,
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


    pub(in crate::gui::views::app_view) fn execute_omron_fins_operation(
        &mut self,
        cx: &mut Context<Self>,
    ) {
        if self.industrial.connected_protocol != Some(ProtocolId::OmronFins) {
            self.set_local_error_message("Connect to an Omron FINS endpoint first", cx);
            return;
        }
        if self.industrial.operation_pending {
            return;
        }
        let area = self
            .industrial
            .fins_area_select
            .read(cx)
            .selected_value()
            .copied()
            .unwrap_or(OMRON_FINS_AREAS[0]);
        let data_type = self
            .industrial
            .fins_data_type_select
            .read(cx)
            .selected_value()
            .copied()
            .unwrap_or(OMRON_FINS_DATA_TYPES[1]);
        let target = match omron_fins_target(
            area,
            &self.industrial.fins_bank_input.read(cx).value(),
            &self.industrial.fins_address_input.read(cx).value(),
            &self.industrial.fins_bit_input.read(cx).value(),
            data_type,
        ) {
            Ok(target) => target,
            Err(error) => {
                self.set_local_error_message(error, cx);
                return;
            }
        };
        let data_type_slug = fins_data_type_slug(data_type)
            .unwrap_or("uint16")
            .to_string();
        let word_order = self
            .industrial
            .fins_word_order_select
            .read(cx)
            .selected_value()
            .copied()
            .unwrap_or(OMRON_FINS_WORD_ORDERS[2])
            .to_string();
        let command = match self.industrial.operation_mode {
            IndustrialOperationMode::Read => {
                let quantity = match self
                    .industrial
                    .fins_quantity_input
                    .read(cx)
                    .value()
                    .trim()
                    .parse::<u32>()
                {
                    Ok(value) if value > 0 => value,
                    _ => {
                        self.set_local_error_message(
                            "Omron FINS read quantity must be greater than zero",
                            cx,
                        );
                        return;
                    }
                };
                IndustrialCommand::ReadOmronFins {
                    target,
                    quantity,
                    data_type: data_type_slug,
                    word_order,
                }
            }
            IndustrialOperationMode::Write => {
                let value = match parse_omron_fins_value(
                    &self.industrial.fins_value_input.read(cx).value(),
                    data_type,
                ) {
                    Ok(value) => value,
                    Err(error) => {
                        self.set_local_error_message(error, cx);
                        return;
                    }
                };
                IndustrialCommand::WriteOmronFins {
                    target,
                    value,
                    data_type: data_type_slug,
                    word_order,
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
