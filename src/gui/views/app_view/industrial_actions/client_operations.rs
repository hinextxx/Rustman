use super::*;

impl RustmanAppView {
    pub(in crate::gui::views::app_view) fn toggle_industrial_connection(&mut self, cx: &mut Context<Self>) {
        if !self.ensure_point_cells_finished(cx) { return; }
        if self.industrial.operation_pending {
            return;
        }
        let serial = match if self.modbus_connected() {
            Ok(None)
        } else {
            self.modbus_serial_settings(false, cx)
        } {
            Ok(value) => value,
            Err(error) => {
                self.set_local_error_message(error, cx);
                return;
            }
        };
        let modbus_connected = self.modbus_connected();
        if self.industrial.connected && !modbus_connected {
            self.set_local_error_message("Disconnect the active industrial session first", cx);
            return;
        }
        let command = if modbus_connected {
            IndustrialCommand::Disconnect
        } else {
            let host = self
                .industrial
                .host_input
                .read(cx)
                .value()
                .trim()
                .to_string();
            if serial.is_none() && host.is_empty() {
                self.set_local_error_message("Modbus host cannot be empty", cx);
                return;
            }
            let port = if serial.is_some() {
                0
            } else {
                match parsed_u16("Modbus port", &self.industrial.port_input.read(cx).value()) {
                    Ok(port) if port > 0 => port,
                    Ok(_) => {
                        self.set_local_error_message("Modbus port must be greater than zero", cx);
                        return;
                    }
                    Err(error) => {
                        self.set_local_error_message(error, cx);
                        return;
                    }
                }
            };
            let unit_id = match self
                .industrial
                .unit_id_input
                .read(cx)
                .value()
                .trim()
                .parse::<u8>()
            {
                Ok(unit_id) => unit_id,
                Err(_) => {
                    self.set_local_error_message("Modbus unit ID must be between 0 and 255", cx);
                    return;
                }
            };
            let timeout_ms = match parsed_u64(
                "Modbus timeout",
                &self.industrial.timeout_input.read(cx).value(),
            ) {
                Ok(timeout_ms) if timeout_ms > 0 => timeout_ms,
                Ok(_) => {
                    self.set_local_error_message("Modbus timeout must be greater than zero", cx);
                    return;
                }
                Err(error) => {
                    self.set_local_error_message(error, cx);
                    return;
                }
            };
            IndustrialCommand::ConnectModbus {
                serial,
                host,
                port,
                unit_id,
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

    pub(in crate::gui::views::app_view) fn execute_industrial_operation(&mut self, cx: &mut Context<Self>) {
        if !self.modbus_connected() {
            self.set_local_error_message("Connect to a Modbus endpoint first", cx);
            return;
        }
        if self.industrial.operation_pending {
            return;
        }
        let area = self
            .industrial
            .area_select
            .read(cx)
            .selected_value()
            .copied()
            .unwrap_or(MODBUS_AREAS[0]);
        let Some(area_slug) = modbus_area_slug(area) else {
            self.set_local_error_message("Select a valid Modbus address space", cx);
            return;
        };
        let address = match parsed_u16(
            "Modbus address",
            &self.industrial.address_input.read(cx).value(),
        ) {
            Ok(address) => address,
            Err(error) => {
                self.set_local_error_message(error, cx);
                return;
            }
        };
        let target = format!("{area_slug}:{address}");
        let command = match self.industrial.operation_mode {
            IndustrialOperationMode::Read => {
                let quantity = match parsed_u16(
                    "Modbus quantity",
                    &self.industrial.quantity_input.read(cx).value(),
                ) {
                    Ok(quantity) if quantity > 0 => quantity,
                    Ok(_) => {
                        self.set_local_error_message(
                            "Modbus quantity must be greater than zero",
                            cx,
                        );
                        return;
                    }
                    Err(error) => {
                        self.set_local_error_message(error, cx);
                        return;
                    }
                };
                IndustrialCommand::ReadModbus { target, quantity }
            }
            IndustrialOperationMode::Write => {
                if !modbus_area_is_writable(area) {
                    self.set_local_error_message(format!("{area} is read-only"), cx);
                    return;
                }
                let values =
                    match parse_register_values(&self.industrial.values_input.read(cx).value()) {
                        Ok(values) => values,
                        Err(error) => {
                            self.set_local_error_message(error, cx);
                            return;
                        }
                    };
                if area == "Coils" && values.iter().any(|value| *value > 1) {
                    self.set_local_error_message("Coil values must be 0 or 1", cx);
                    return;
                }
                IndustrialCommand::WriteModbus { target, values }
            }
        };
        self.industrial.operation_pending = true;
        if let Err(error) = self.industrial.runtime.send(command) {
            self.industrial.operation_pending = false;
            self.set_local_error_message(error, cx);
        }
        cx.notify();
    }

    pub(in crate::gui::views::app_view) fn toggle_opcua_connection(&mut self, cx: &mut Context<Self>) {
        if !self.ensure_point_cells_finished(cx) { return; }
        if self.industrial.operation_pending {
            return;
        }
        let opcua_connected = self.industrial.connected_protocol == Some(ProtocolId::OpcUa);
        if self.industrial.connected && !opcua_connected {
            self.set_local_error_message("Disconnect the active industrial session first", cx);
            return;
        }
        let command = if opcua_connected {
            IndustrialCommand::Disconnect
        } else {
            let host = self
                .industrial
                .opcua_host_input
                .read(cx)
                .value()
                .trim()
                .to_string();
            if host.is_empty() {
                self.set_local_error_message("OPC UA host cannot be empty", cx);
                return;
            }
            let port = match parsed_u16(
                "OPC UA port",
                &self.industrial.opcua_port_input.read(cx).value(),
            ) {
                Ok(port) if port > 0 => port,
                Ok(_) => {
                    self.set_local_error_message("OPC UA port must be greater than zero", cx);
                    return;
                }
                Err(error) => {
                    self.set_local_error_message(error, cx);
                    return;
                }
            };
            let timeout_ms = match parsed_u64(
                "OPC UA timeout",
                &self.industrial.client_timeout(IndustrialMode::OpcUa).read(cx).value(),
            ) {
                Ok(timeout_ms) if timeout_ms > 0 => timeout_ms,
                Ok(_) => {
                    self.set_local_error_message("OPC UA timeout must be greater than zero", cx);
                    return;
                }
                Err(error) => {
                    self.set_local_error_message(error, cx);
                    return;
                }
            };
            IndustrialCommand::ConnectOpcUa {
                security: self.industrial.opcua_security.clone(),
                host,
                port,
                endpoint_path: normalized_endpoint_path(
                    &self.industrial.opcua_path_input.read(cx).value(),
                ),
                username: self
                    .industrial
                    .opcua_username_input
                    .read(cx)
                    .value()
                    .trim()
                    .into(),
                password: self
                    .industrial
                    .opcua_password_input
                    .read(cx)
                    .value()
                    .to_string(),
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

    pub(in crate::gui::views::app_view) fn execute_opcua_operation(&mut self, cx: &mut Context<Self>) {
        if self.industrial.connected_protocol != Some(ProtocolId::OpcUa) {
            self.set_local_error_message("Connect to an OPC UA endpoint first", cx);
            return;
        }
        if self.industrial.operation_pending {
            return;
        }
        let node_id = self
            .industrial
            .opcua_node_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        if node_id.is_empty() {
            self.set_local_error_message("Enter an OPC UA node ID such as ns=2;s=temperature", cx);
            return;
        }
        let command = match self.industrial.operation_mode {
            IndustrialOperationMode::Read => {
                self.inspect_opcua(rustman_iot_api::OperationKind::Read, false, false, cx);
                return;
            }
            IndustrialOperationMode::Write => {
                let data_type = self
                    .industrial
                    .opcua_data_type_select
                    .read(cx)
                    .selected_value()
                    .copied()
                    .unwrap_or(OPCUA_DATA_TYPES[2]);
                let value = match parse_opcua_value(
                    &self.industrial.opcua_value_input.read(cx).value(),
                    data_type,
                ) {
                    Ok(value) => value,
                    Err(error) => {
                        self.set_local_error_message(error, cx);
                        return;
                    }
                };
                IndustrialCommand::WriteOpcUa {
                    node_id,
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

    pub(in crate::gui::views::app_view) fn inspect_opcua(
        &mut self,
        operation: rustman_iot_api::OperationKind,
        endpoints: bool,
        subscription: bool,
        cx: &mut Context<Self>,
    ) {
        use rustman_iot_api::{DataValue, OperationRequest};
        if self.industrial.operation_pending {
            return;
        }
        if self.industrial.connected_protocol != Some(ProtocolId::OpcUa) {
            self.set_local_error_message("Connect to an OPC UA endpoint first", cx);
            return;
        }
        let target = self
            .industrial
            .opcua_node_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let mut options =
            std::collections::BTreeMap::from([("metadata".into(), DataValue::Boolean(true))]);
        if target.starts_with('[') && !subscription && !endpoints {
            match serde_json::from_str::<Vec<String>>(&target) {
                Ok(nodes) if !nodes.is_empty() && nodes.len() <= 64 => {
                    options.insert(
                        "nodes".into(),
                        DataValue::List(nodes.into_iter().map(DataValue::Text).collect()),
                    );
                }
                _ => {
                    self.set_local_error_message(
                        "Enter a node ID or a JSON array of 1-64 node IDs",
                        cx,
                    );
                    return;
                }
            }
        }
        if endpoints {
            options.insert("endpoints".into(), DataValue::Boolean(true));
        }
        if subscription {
            options.insert("subscription".into(), DataValue::Boolean(true));
        }
        let target = if operation == rustman_iot_api::OperationKind::Discover
            && !endpoints
            && target.starts_with('[')
        {
            "i=84".into()
        } else {
            target
        };
        self.industrial.operation_pending = true;
        if let Err(error) = self
            .industrial
            .runtime
            .send(IndustrialCommand::InspectOpcUa {
                request: OperationRequest {
                    operation,
                    target,
                    quantity: None,
                    value: None,
                    options,
                },
            })
        {
            self.industrial.operation_pending = false;
            self.set_local_error_message(error, cx);
        }
        cx.notify();
    }
}
