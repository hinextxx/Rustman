use super::*;

fn s7_area_slug(label: &str) -> Option<&'static str> {
    match label {
        "Data Block" => Some("db"),
        "Markers" => Some("markers"),
        "Inputs" => Some("inputs"),
        "Outputs" => Some("outputs"),
        _ => None,
    }
}

fn s7_data_type_slug(label: &str) -> Option<&'static str> {
    match label {
        "Bool" => Some("bool"),
        "Byte" => Some("byte"),
        "UInt16" => Some("uint16"),
        "Int16" => Some("int16"),
        "UInt32" => Some("uint32"),
        "Int32" => Some("int32"),
        "Float32" => Some("float32"),
        "Float64" => Some("float64"),
        "Bytes" => Some("bytes"),
        _ => None,
    }
}

fn s7_connection_type(label: &str) -> Option<u16> {
    match label {
        "PG" => Some(1),
        "OP" => Some(2),
        "S7 Basic" => Some(3),
        _ => None,
    }
}

pub(super) fn siemens_s7_target(
    area: &str,
    db_number: &str,
    offset: &str,
    bit: &str,
    data_type: &str,
) -> Result<String, String> {
    let area = s7_area_slug(area).ok_or_else(|| "Select a Siemens S7 area".to_string())?;
    let data_type =
        s7_data_type_slug(data_type).ok_or_else(|| "Select a Siemens S7 data type".to_string())?;
    let offset = offset
        .trim()
        .parse::<u16>()
        .map_err(|_| "Siemens S7 byte offset must be between 0 and 65535".to_string())?;
    let prefix = if area == "db" {
        let db_number = db_number
            .trim()
            .parse::<u16>()
            .map_err(|_| "Siemens S7 DB number must be between 0 and 65535".to_string())?;
        format!("db:{db_number}:{offset}:{data_type}")
    } else {
        format!("{area}:{offset}:{data_type}")
    };
    if data_type == "bool" {
        let bit = bit
            .trim()
            .parse::<u8>()
            .map_err(|_| "Siemens S7 bit offset must be between 0 and 7".to_string())?;
        if bit > 7 {
            return Err("Siemens S7 bit offset must be between 0 and 7".into());
        }
        Ok(format!("{prefix}:{bit}"))
    } else {
        Ok(prefix)
    }
}

pub(super) fn parse_siemens_s7_value(input: &str, data_type: &str) -> Result<DataValue, String> {
    let input = input.trim();
    match data_type {
        "Bool" => input
            .parse::<bool>()
            .map(DataValue::Boolean)
            .map_err(|_| "Siemens S7 Bool values must be true or false".into()),
        "Byte" => parse_unsigned::<u8>(input, data_type),
        "UInt16" => parse_unsigned::<u16>(input, data_type),
        "UInt32" => parse_unsigned::<u32>(input, data_type),
        "Int16" => parse_signed::<i16>(input, data_type),
        "Int32" => parse_signed::<i32>(input, data_type),
        "Float32" | "Float64" => input
            .parse::<f64>()
            .map(DataValue::Float)
            .map_err(|_| format!("Siemens S7 {data_type} value must be a finite number"))
            .and_then(|value| match value {
                DataValue::Float(value) if value.is_finite() => Ok(DataValue::Float(value)),
                _ => Err(format!(
                    "Siemens S7 {data_type} value must be a finite number"
                )),
            }),
        "Bytes" => {
            let bytes = input
                .split([',', ' ', '\n', '\t'])
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(|value| {
                    value
                        .parse::<u8>()
                        .map_err(|_| format!("Siemens S7 byte '{value}' must be between 0 and 255"))
                })
                .collect::<Result<Vec<_>, _>>()?;
            if bytes.is_empty() {
                Err("Enter at least one Siemens S7 byte".into())
            } else {
                Ok(DataValue::Bytes(bytes))
            }
        }
        _ => Err(format!("Unsupported Siemens S7 data type: {data_type}")),
    }
}

fn parse_signed<T>(input: &str, data_type: &str) -> Result<DataValue, String>
where
    T: std::str::FromStr + Into<i64>,
{
    input
        .parse::<T>()
        .map(Into::into)
        .map(DataValue::Signed)
        .map_err(|_| format!("Siemens S7 {data_type} value is out of range"))
}

fn parse_unsigned<T>(input: &str, data_type: &str) -> Result<DataValue, String>
where
    T: std::str::FromStr + Into<u64>,
{
    input
        .parse::<T>()
        .map(Into::into)
        .map(DataValue::Unsigned)
        .map_err(|_| format!("Siemens S7 {data_type} value is out of range"))
}

impl RustmanAppView {
    pub(in crate::gui::views::app_view) fn toggle_siemens_s7_connection(
        &mut self,
        cx: &mut Context<Self>,
    ) {
        if !self.ensure_point_cells_finished(cx) { return; }
        if self.industrial.operation_pending {
            return;
        }
        let connected = self.industrial.connected_protocol == Some(ProtocolId::SiemensS7);
        if self.industrial.connected && !connected {
            self.set_local_error_message("Disconnect the active industrial session first", cx);
            return;
        }
        let command = if connected {
            IndustrialCommand::Disconnect
        } else {
            let host = self
                .industrial
                .s7_host_input
                .read(cx)
                .value()
                .trim()
                .to_string();
            if host.is_empty() {
                self.set_local_error_message("Siemens S7 host cannot be empty", cx);
                return;
            }
            let port = match parsed_u16(
                "Siemens S7 port",
                &self.industrial.s7_port_input.read(cx).value(),
            ) {
                Ok(port) if port > 0 => port,
                Ok(_) => {
                    self.set_local_error_message("Siemens S7 port must be greater than zero", cx);
                    return;
                }
                Err(error) => {
                    self.set_local_error_message(error, cx);
                    return;
                }
            };
            let rack = match parsed_u16(
                "Siemens S7 rack",
                &self.industrial.s7_rack_input.read(cx).value(),
            ) {
                Ok(rack) if rack <= 7 => rack,
                _ => {
                    self.set_local_error_message("Siemens S7 rack must be between 0 and 7", cx);
                    return;
                }
            };
            let slot = match parsed_u16(
                "Siemens S7 slot",
                &self.industrial.s7_slot_input.read(cx).value(),
            ) {
                Ok(slot) if slot <= 31 => slot,
                _ => {
                    self.set_local_error_message("Siemens S7 slot must be between 0 and 31", cx);
                    return;
                }
            };
            let connection_type = self
                .industrial
                .s7_connection_type_select
                .read(cx)
                .selected_value()
                .copied()
                .and_then(s7_connection_type)
                .unwrap_or(1);
            let timeout_ms = match parsed_u64(
                "Siemens S7 timeout",
                &self.industrial.client_timeout(IndustrialMode::SiemensS7).read(cx).value(),
            ) {
                Ok(timeout_ms) if timeout_ms > 0 => timeout_ms,
                _ => {
                    self.set_local_error_message(
                        "Siemens S7 timeout must be greater than zero",
                        cx,
                    );
                    return;
                }
            };
            IndustrialCommand::ConnectSiemensS7 {
                host,
                port,
                rack,
                slot,
                connection_type,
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

    pub(in crate::gui::views::app_view) fn toggle_siemens_s7_simulator(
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
                .s7_simulator_bind_input
                .read(cx)
                .value()
                .trim()
                .to_string();
            if bind.parse::<std::net::SocketAddr>().is_err() {
                self.set_local_error_message(
                    "Siemens S7 simulator bind must use an IP address and port",
                    cx,
                );
                return;
            }
            let memory_size = match parsed_u64(
                "Siemens S7 simulator memory size",
                &self.industrial.s7_simulator_memory_input.read(cx).value(),
            ) {
                Ok(value) if value > 0 => value,
                _ => {
                    self.set_local_error_message(
                        "Siemens S7 simulator memory size must be greater than zero",
                        cx,
                    );
                    return;
                }
            };
            let max_connections = match parsed_u64(
                "Siemens S7 simulator max connections",
                &self
                    .industrial
                    .s7_simulator_connections_input
                    .read(cx)
                    .value(),
            ) {
                Ok(value) if value > 0 => value,
                _ => {
                    self.set_local_error_message(
                        "Siemens S7 simulator max connections must be greater than zero",
                        cx,
                    );
                    return;
                }
            };
            let (devices, points) =
                match self.industrial_simulator_data(IndustrialMode::SiemensS7, cx) {
                    Ok(data) => data,
                    Err(error) => {
                        self.set_local_error_message(error, cx);
                        return;
                    }
                };
            IndustrialCommand::StartSiemensS7Simulator {
                bind,
                memory_size,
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


    pub(in crate::gui::views::app_view) fn execute_siemens_s7_operation(
        &mut self,
        cx: &mut Context<Self>,
    ) {
        if self.industrial.connected_protocol != Some(ProtocolId::SiemensS7) {
            self.set_local_error_message("Connect to a Siemens S7 endpoint first", cx);
            return;
        }
        if self.industrial.operation_pending {
            return;
        }
        let area = self
            .industrial
            .s7_area_select
            .read(cx)
            .selected_value()
            .copied()
            .unwrap_or(SIEMENS_S7_AREAS[0]);
        let data_type = self
            .industrial
            .s7_data_type_select
            .read(cx)
            .selected_value()
            .copied()
            .unwrap_or(SIEMENS_S7_DATA_TYPES[2]);
        let target = match siemens_s7_target(
            area,
            &self.industrial.s7_db_input.read(cx).value(),
            &self.industrial.s7_offset_input.read(cx).value(),
            &self.industrial.s7_bit_input.read(cx).value(),
            data_type,
        ) {
            Ok(target) => target,
            Err(error) => {
                self.set_local_error_message(error, cx);
                return;
            }
        };
        let data_type_slug = s7_data_type_slug(data_type).unwrap_or("uint16").to_string();
        let command = match self.industrial.operation_mode {
            IndustrialOperationMode::Read => {
                let quantity = match self
                    .industrial
                    .s7_quantity_input
                    .read(cx)
                    .value()
                    .trim()
                    .parse::<u32>()
                {
                    Ok(quantity) if quantity > 0 => quantity,
                    _ => {
                        self.set_local_error_message(
                            "Siemens S7 read quantity must be greater than zero",
                            cx,
                        );
                        return;
                    }
                };
                IndustrialCommand::ReadSiemensS7 {
                    target,
                    quantity,
                    data_type: data_type_slug,
                }
            }
            IndustrialOperationMode::Write => {
                let value = match parse_siemens_s7_value(
                    &self.industrial.s7_value_input.read(cx).value(),
                    data_type,
                ) {
                    Ok(value) => value,
                    Err(error) => {
                        self.set_local_error_message(error, cx);
                        return;
                    }
                };
                IndustrialCommand::WriteSiemensS7 {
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
