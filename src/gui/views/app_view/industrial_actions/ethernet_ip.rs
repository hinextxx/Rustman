use super::*;

fn parse_ethernet_ip_value(input: &str, data_type: &str) -> Result<DataValue, String> {
    let input = input.trim();
    match data_type {
        "BOOL" => input
            .parse::<bool>()
            .map(DataValue::Boolean)
            .map_err(|_| "EtherNet/IP BOOL values must be true or false".into()),
        "SINT" => parse_signed::<i8>(input, data_type),
        "INT" => parse_signed::<i16>(input, data_type),
        "DINT" => parse_signed::<i32>(input, data_type),
        "LINT" => input
            .parse::<i64>()
            .map(DataValue::Signed)
            .map_err(|_| "EtherNet/IP LINT value is out of range".into()),
        "USINT" => parse_unsigned::<u8>(input, data_type),
        "UINT" => parse_unsigned::<u16>(input, data_type),
        "UDINT" => parse_unsigned::<u32>(input, data_type),
        "ULINT" => input
            .parse::<u64>()
            .map(DataValue::Unsigned)
            .map_err(|_| "EtherNet/IP ULINT value is out of range".into()),
        "REAL" | "LREAL" => input
            .parse::<f64>()
            .map(DataValue::Float)
            .map_err(|_| format!("EtherNet/IP {data_type} value must be a number")),
        "STRING" => Ok(DataValue::Text(input.into())),
        _ => Err(format!("Unsupported EtherNet/IP data type: {data_type}")),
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
        .map_err(|_| format!("EtherNet/IP {data_type} value is out of range"))
}

fn parse_unsigned<T>(input: &str, data_type: &str) -> Result<DataValue, String>
where
    T: std::str::FromStr + Into<u64>,
{
    input
        .parse::<T>()
        .map(Into::into)
        .map(DataValue::Unsigned)
        .map_err(|_| format!("EtherNet/IP {data_type} value is out of range"))
}

impl RustmanAppView {
    pub(in crate::gui::views::app_view) fn toggle_ethernet_ip_connection(
        &mut self,
        cx: &mut Context<Self>,
    ) {
        if !self.ensure_point_cells_finished(cx) { return; }
        if self.industrial.operation_pending {
            return;
        }
        let connected = self.industrial.connected_protocol == Some(ProtocolId::EthernetIp);
        if self.industrial.connected && !connected {
            self.set_local_error_message("Disconnect the active industrial session first", cx);
            return;
        }
        let command = if connected {
            IndustrialCommand::Disconnect
        } else {
            let host = self
                .industrial
                .ethernet_ip_host_input
                .read(cx)
                .value()
                .trim()
                .to_string();
            if host.is_empty() {
                self.set_local_error_message("EtherNet/IP host cannot be empty", cx);
                return;
            }
            let port = match parsed_u16(
                "EtherNet/IP port",
                &self.industrial.ethernet_ip_port_input.read(cx).value(),
            ) {
                Ok(port) if port > 0 => port,
                Ok(_) => {
                    self.set_local_error_message("EtherNet/IP port must be greater than zero", cx);
                    return;
                }
                Err(error) => {
                    self.set_local_error_message(error, cx);
                    return;
                }
            };
            let timeout_ms = match parsed_u64(
                "EtherNet/IP timeout",
                &self.industrial.client_timeout(IndustrialMode::EthernetIp).read(cx).value(),
            ) {
                Ok(timeout_ms) if timeout_ms > 0 => timeout_ms,
                Ok(_) => {
                    self.set_local_error_message(
                        "EtherNet/IP timeout must be greater than zero",
                        cx,
                    );
                    return;
                }
                Err(error) => {
                    self.set_local_error_message(error, cx);
                    return;
                }
            };
            IndustrialCommand::ConnectEthernetIp {
                host,
                port,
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

    pub(in crate::gui::views::app_view) fn toggle_ethernet_ip_simulator(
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
                .ethernet_ip_simulator_bind_input
                .read(cx)
                .value()
                .trim()
                .to_string();
            if bind.parse::<std::net::SocketAddr>().is_err() {
                self.set_local_error_message(
                    "EtherNet/IP simulator bind must use an IP address and port",
                    cx,
                );
                return;
            }
            let (devices, points) =
                match self.industrial_simulator_data(IndustrialMode::EthernetIp, cx) {
                    Ok(data) => data,
                    Err(error) => {
                        self.set_local_error_message(error, cx);
                        return;
                    }
                };
            IndustrialCommand::StartEthernetIpSimulator {
                bind,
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

    pub(in crate::gui::views::app_view) fn execute_ethernet_ip_operation(
        &mut self,
        cx: &mut Context<Self>,
    ) {
        if self.industrial.connected_protocol != Some(ProtocolId::EthernetIp) {
            self.set_local_error_message("Connect to an EtherNet/IP endpoint first", cx);
            return;
        }
        if self.industrial.operation_pending {
            return;
        }
        let tag = self
            .industrial
            .ethernet_ip_tag_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        if tag.is_empty() {
            self.set_local_error_message("Enter an EtherNet/IP tag name", cx);
            return;
        }
        let command = match self.industrial.operation_mode {
            IndustrialOperationMode::Read => IndustrialCommand::ReadEthernetIp { tag },
            IndustrialOperationMode::Write => {
                let data_type = self
                    .industrial
                    .ethernet_ip_data_type_select
                    .read(cx)
                    .selected_value()
                    .copied()
                    .unwrap_or(ETHERNET_IP_DATA_TYPES[3]);
                let value = match parse_ethernet_ip_value(
                    &self.industrial.ethernet_ip_value_input.read(cx).value(),
                    data_type,
                ) {
                    Ok(value) => value,
                    Err(error) => {
                        self.set_local_error_message(error, cx);
                        return;
                    }
                };
                IndustrialCommand::WriteEthernetIp {
                    tag,
                    value,
                    data_type: data_type.to_ascii_lowercase(),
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
