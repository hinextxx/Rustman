use super::*;

fn bacnet_object_type_slug(label: &str) -> Option<&'static str> {
    match label {
        "Analog Value" => Some("analog-value"),
        "Binary Value" => Some("binary-value"),
        "Integer Value" => Some("integer-value"),
        "Character String Value" => Some("character-string-value"),
        "Device" => Some("device"),
        _ => None,
    }
}

fn bacnet_property_slug(label: &str) -> Option<&'static str> {
    match label {
        "Present Value" => Some("present-value"),
        "Object Name" => Some("object-name"),
        "Description" => Some("description"),
        "Units" => Some("units"),
        "Object List" => Some("object-list"),
        "Priority Array" => Some("priority-array"),
        "Relinquish Default" => Some("relinquish-default"),
        "Status Flags" => Some("status-flags"),
        _ => None,
    }
}

fn bacnet_data_type_slug(label: &str) -> Option<&'static str> {
    match label {
        "Real" => Some("real"),
        "Enumerated" => Some("enumerated"),
        "Signed" => Some("signed"),
        "Unsigned" => Some("unsigned"),
        "Character String" => Some("character-string"),
        "Boolean" => Some("boolean"),
        "Octet String" => Some("octet-string"),
        "Double" => Some("double"),
        "Null (relinquish)" => Some("null"),
        _ => None,
    }
}

pub(super) fn bacnet_target(
    object_type: &str,
    instance: &str,
    property: &str,
) -> Result<String, String> {
    let object_type = bacnet_object_type_slug(object_type)
        .ok_or_else(|| "Select a supported BACnet object type".to_string())?;
    let instance = instance
        .trim()
        .parse::<u32>()
        .map_err(|_| "BACnet object instance must be an unsigned integer".to_string())?;
    if instance > 4_194_303 {
        return Err("BACnet object instance must be at most 4194303".into());
    }
    let property = bacnet_property_slug(property)
        .ok_or_else(|| "Select a supported BACnet property".to_string())?;
    Ok(format!("{object_type}:{instance}/{property}"))
}

pub(super) fn parse_bacnet_value(input: &str, data_type: &str) -> Result<DataValue, String> {
    let input = input.trim();
    match data_type {
        "Null (relinquish)" => Ok(DataValue::Null),
        "Real" | "Double" => input
            .parse::<f64>()
            .map(DataValue::Float)
            .map_err(|_| format!("BACnet {data_type} value must be a number")),
        "Enumerated" | "Unsigned" => input
            .parse::<u64>()
            .map(DataValue::Unsigned)
            .map_err(|_| format!("BACnet {data_type} value must be an unsigned integer")),
        "Signed" => input
            .parse::<i32>()
            .map(|value| DataValue::Signed(i64::from(value)))
            .map_err(|_| "BACnet Signed value must be a 32-bit integer".into()),
        "Character String" => Ok(DataValue::Text(input.into())),
        "Boolean" => input
            .parse::<bool>()
            .map(DataValue::Boolean)
            .map_err(|_| "BACnet Boolean value must be true or false".into()),
        "Octet String" => {
            let bytes = input
                .split([',', ' ', '\n', '\t'])
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(|value| {
                    value.parse::<u8>().map_err(|_| {
                        format!("BACnet Octet String byte '{value}' must be between 0 and 255")
                    })
                })
                .collect::<Result<Vec<_>, _>>()?;
            if bytes.is_empty() {
                Err("Enter at least one byte for a BACnet Octet String".into())
            } else {
                Ok(DataValue::Bytes(bytes))
            }
        }
        _ => Err(format!("Unsupported BACnet data type: {data_type}")),
    }
}

impl RustmanAppView {
    pub(in crate::gui::views::app_view) fn toggle_bacnet_connection(
        &mut self,
        cx: &mut Context<Self>,
    ) {
        if !self.ensure_point_cells_finished(cx) { return; }
        if self.industrial.operation_pending {
            return;
        }
        let connected = self.industrial.connected_protocol == Some(ProtocolId::BacnetIp);
        if self.industrial.connected && !connected {
            self.set_local_error_message("Disconnect the active industrial session first", cx);
            return;
        }
        let command = if connected {
            IndustrialCommand::Disconnect
        } else {
            let host = self
                .industrial
                .bacnet_host_input
                .read(cx)
                .value()
                .trim()
                .to_string();
            if host.parse::<std::net::Ipv4Addr>().is_err() {
                self.set_local_error_message("BACnet/IP host must be an IPv4 address", cx);
                return;
            }
            let port = match parsed_u16(
                "BACnet/IP port",
                &self.industrial.bacnet_port_input.read(cx).value(),
            ) {
                Ok(port) if port > 0 => port,
                Ok(_) => {
                    self.set_local_error_message("BACnet/IP port must be greater than zero", cx);
                    return;
                }
                Err(error) => {
                    self.set_local_error_message(error, cx);
                    return;
                }
            };
            let timeout_ms = match parsed_u64(
                "BACnet/IP timeout",
                &self.industrial.client_timeout(IndustrialMode::Bacnet).read(cx).value(),
            ) {
                Ok(timeout_ms) if timeout_ms > 0 => timeout_ms,
                Ok(_) => {
                    self.set_local_error_message("BACnet/IP timeout must be greater than zero", cx);
                    return;
                }
                Err(error) => {
                    self.set_local_error_message(error, cx);
                    return;
                }
            };
            IndustrialCommand::ConnectBacnetIp {
                host,
                port,
                local_interface: match self.industrial.bacnet.read(cx).draft(cx) {
                    Ok(draft) => draft.local_interface,
                    Err(error) => { self.set_local_error_message(error,cx); return; }
                },
                local_port: self.industrial.bacnet.read(cx).draft(cx).expect("validated draft").local_port,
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

    pub(in crate::gui::views::app_view) fn toggle_bacnet_simulator(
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
                .bacnet_simulator_bind_input
                .read(cx)
                .value()
                .trim()
                .to_string();
            let Ok(address) = bind.parse::<std::net::SocketAddr>() else {
                self.set_local_error_message(
                    "BACnet/IP simulator bind must use an IP address and port",
                    cx,
                );
                return;
            };
            if !address.is_ipv4() {
                self.set_local_error_message(
                    "BACnet/IP simulator currently requires an IPv4 bind address",
                    cx,
                );
                return;
            }
            let device_instance = match self
                .industrial
                .bacnet_simulator_device_input
                .read(cx)
                .value()
                .trim()
                .parse::<u32>()
            {
                Ok(value) if value <= 4_194_303 => value,
                _ => {
                    self.set_local_error_message(
                        "BACnet device instance must be between 0 and 4194303",
                        cx,
                    );
                    return;
                }
            };
            let (devices, points) = match self.industrial_simulator_data(IndustrialMode::Bacnet, cx)
            {
                Ok(data) => data,
                Err(error) => {
                    self.set_local_error_message(error, cx);
                    return;
                }
            };
            IndustrialCommand::StartBacnetIpSimulator {
                bind,
                device_instance,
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


    pub(in crate::gui::views::app_view) fn execute_bacnet_operation(
        &mut self,
        cx: &mut Context<Self>,
    ) {
        if self.industrial.connected_protocol != Some(ProtocolId::BacnetIp) {
            self.set_local_error_message("Connect to a BACnet/IP endpoint first", cx);
            return;
        }
        if self.industrial.operation_pending {
            return;
        }
        let object_type = self
            .industrial
            .bacnet_object_type_select
            .read(cx)
            .selected_value()
            .copied()
            .unwrap_or(BACNET_OBJECT_TYPES[0]);
        let property = self
            .industrial
            .bacnet_property_select
            .read(cx)
            .selected_value()
            .copied()
            .unwrap_or(BACNET_PROPERTIES[0]);
        let target = match bacnet_target(
            object_type,
            &self.industrial.bacnet_instance_input.read(cx).value(),
            property,
        ) {
            Ok(target) => target,
            Err(error) => {
                self.set_local_error_message(error, cx);
                return;
            }
        };
        let command = match self.industrial.operation_mode {
            IndustrialOperationMode::Read => IndustrialCommand::ReadBacnetIp { target },
            IndustrialOperationMode::Write => {
                let data_type = self
                    .industrial
                    .bacnet_data_type_select
                    .read(cx)
                    .selected_value()
                    .copied()
                    .unwrap_or(BACNET_DATA_TYPES[0]);
                let value = match parse_bacnet_value(
                    &self.industrial.bacnet_value_input.read(cx).value(),
                    data_type,
                ) {
                    Ok(value) => value,
                    Err(error) => {
                        self.set_local_error_message(error, cx);
                        return;
                    }
                };
                let priority = match self
                    .industrial
                    .bacnet_priority_input
                    .read(cx)
                    .value()
                    .trim()
                    .parse::<u8>()
                {
                    Ok(priority) if (1..=16).contains(&priority) => priority,
                    _ => {
                        self.set_local_error_message(
                            "BACnet write priority must be between 1 and 16",
                            cx,
                        );
                        return;
                    }
                };
                let Some(data_type) = bacnet_data_type_slug(data_type) else {
                    self.set_local_error_message("Select a supported BACnet data type", cx);
                    return;
                };
                IndustrialCommand::WriteBacnetIp {
                    target,
                    value,
                    data_type: data_type.into(),
                    priority,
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
