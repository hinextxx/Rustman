mod point_definitions;
mod navigation;

mod service_lifecycle;

mod client_operations;

mod events;

use super::common::default_dialog_directory;
use super::*;
use crate::gui::industrial::{
    definition_exchange::{self, PointTableFormat},
    display_data_value,
    parse_register_values,
};
use crate::gui::session::{
    default_industrial_simulator_profile, IndustrialSimulatorPointDraft,
    IndustrialSimulatorProfileDraft,
};
use gpui_kit::component::{dialog::DialogButtonProps, label::Label};
use rustman_iot_api::{
    DataValue, DiagnosticDirection, ProtocolId, SimulatorDataPoint, SimulatorDevice,
    SimulatorEvent, SimulatorEventKind, SimulatorPointAccess,
};

mod point_mutations;
mod point_paste;
pub(super) mod inline_cells;
mod bacnet;
mod ethernet_ip;
mod mitsubishi_mc;
mod omron_fins;
mod siemens_s7;

fn parsed_u16(label: &str, value: &str) -> Result<u16, String> {
    value
        .trim()
        .parse::<u16>()
        .map_err(|_| format!("{label} must be between 0 and 65535"))
}

fn parsed_u64(label: &str, value: &str) -> Result<u64, String> {
    value
        .trim()
        .parse::<u64>()
        .map_err(|_| format!("{label} must be an unsigned integer"))
}

fn modbus_area_slug(label: &str) -> Option<&'static str> {
    match label {
        "Holding Registers" => Some("holding"),
        "Input Registers" => Some("input"),
        "Coils" => Some("coil"),
        "Discrete Inputs" => Some("discrete"),
        _ => None,
    }
}

fn modbus_area_is_writable(label: &str) -> bool {
    matches!(label, "Holding Registers" | "Coils")
}

pub(super) fn industrial_value_text(value: &DataValue) -> String {
    serde_json::to_string_pretty(&display_data_value(value))
        .unwrap_or_else(|_| format!("{value:?}"))
}

fn industrial_protocol_label(protocol: &ProtocolId) -> &'static str {
    match protocol {
        ProtocolId::ModbusTcp => "Modbus TCP",
        ProtocolId::OpcUa => "OPC UA",
        ProtocolId::EthernetIp => "EtherNet/IP",
        ProtocolId::BacnetIp => "BACnet/IP",
        ProtocolId::Iec104 => "IEC 104",
        ProtocolId::SiemensS7 => "Siemens S7",
        ProtocolId::OmronFins => "Omron FINS",
        ProtocolId::MitsubishiMc => "Mitsubishi MC",
        _ => "Industrial protocol",
    }
}

fn simulator_event_source(kind: &SimulatorEventKind) -> &'static str {
    match kind {
        SimulatorEventKind::ConnectionOpened => "Connected",
        SimulatorEventKind::ConnectionClosed => "Disconnected",
        SimulatorEventKind::Request => "Simulator RX",
        SimulatorEventKind::Response => "Simulator TX",
        SimulatorEventKind::Error => "Simulator Error",
    }
}

fn simulator_event_detail(event: &SimulatorEvent) -> Option<String> {
    let mut details = Vec::new();
    if let Some(peer) = event.peer.as_deref() {
        details.push(format!("Peer: {peer}"));
    }
    if let Some(operation) = event.operation.as_ref() {
        details.push(format!("Operation: {operation:?}"));
    }
    if let Some(target) = event.target.as_deref() {
        details.push(format!("Target: {target}"));
    }
    if let Some(value) = event.value.as_ref() {
        details.push(format!("Value:\n{}", industrial_value_text(value)));
    }
    if !event.raw.is_empty() {
        let label = if event.raw_truncated {
            "Raw (truncated)"
        } else {
            "Raw"
        };
        details.push(format!("{label}:\n{}", format_hex(&event.raw)));
    }
    (!details.is_empty()).then(|| details.join("\n\n"))
}

fn format_hex(bytes: &[u8]) -> String {
    bytes
        .chunks(16)
        .map(|chunk| {
            chunk
                .iter()
                .map(|byte| format!("{byte:02X}"))
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn parse_typed_plc_value(
    protocol: &str,
    input: &str,
    data_type: &str,
    bytes_must_be_even: bool,
) -> Result<DataValue, String> {
    let input = input.trim();
    match data_type {
        "Bool" => input
            .parse::<bool>()
            .map(DataValue::Boolean)
            .map_err(|_| format!("{protocol} Bool values must be true or false")),
        "UInt16" => parse_plc_unsigned::<u16>(protocol, input, data_type),
        "UInt32" => parse_plc_unsigned::<u32>(protocol, input, data_type),
        "UInt64" => parse_plc_unsigned::<u64>(protocol, input, data_type),
        "Int16" => parse_plc_signed::<i16>(protocol, input, data_type),
        "Int32" => parse_plc_signed::<i32>(protocol, input, data_type),
        "Int64" => parse_plc_signed::<i64>(protocol, input, data_type),
        "Float32" | "Float64" => input
            .parse::<f64>()
            .map(DataValue::Float)
            .map_err(|_| format!("{protocol} {data_type} value must be a finite number"))
            .and_then(|value| match value {
                DataValue::Float(value) if value.is_finite() => Ok(DataValue::Float(value)),
                _ => Err(format!(
                    "{protocol} {data_type} value must be a finite number"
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
                        .map_err(|_| format!("{protocol} byte '{value}' must be between 0 and 255"))
                })
                .collect::<Result<Vec<_>, _>>()?;
            if bytes.is_empty() {
                Err(format!("{protocol} byte writes cannot be empty"))
            } else if bytes_must_be_even && !bytes.len().is_multiple_of(2) {
                Err(format!(
                    "{protocol} byte writes require an even number of bytes"
                ))
            } else {
                Ok(DataValue::Bytes(bytes))
            }
        }
        _ => Err(format!("Unsupported {protocol} data type: {data_type}")),
    }
}

fn parse_plc_signed<T>(protocol: &str, input: &str, data_type: &str) -> Result<DataValue, String>
where
    T: std::str::FromStr + Into<i64>,
{
    input
        .parse::<T>()
        .map(Into::into)
        .map(DataValue::Signed)
        .map_err(|_| format!("{protocol} {data_type} value is out of range"))
}

fn parse_plc_unsigned<T>(protocol: &str, input: &str, data_type: &str) -> Result<DataValue, String>
where
    T: std::str::FromStr + Into<u64>,
{
    input
        .parse::<T>()
        .map(Into::into)
        .map(DataValue::Unsigned)
        .map_err(|_| format!("{protocol} {data_type} value is out of range"))
}

fn normalized_endpoint_path(path: &str) -> String {
    let path = path.trim();
    if path.is_empty() {
        "/".into()
    } else if path.starts_with('/') {
        path.into()
    } else {
        format!("/{path}")
    }
}

pub(super) use rustman_iot_application::definitions::parse_value as parse_simulator_point_value;
use rustman_iot_application::definitions;
use rustman_iot_application::definitions::validate_count as validate_industrial_point_count;

fn new_simulator_point(mode: IndustrialMode, sequence: usize) -> IndustrialSimulatorPointDraft {
    let number = sequence + 1;
    let (device_id, target, data_type) = match mode {
        IndustrialMode::Snmp => ("", format!("1.3.6.1.4.1.99999.{number}"), "counter64"),
        IndustrialMode::Dlt645 => ("meter", format!("{:012}:00010000", 11 + sequence), "float64"),
        IndustrialMode::Iec104 => ("station", format!("1:{}", 100 + sequence), "int16"),
        IndustrialMode::Modbus => ("1", format!("holding:{}", 100 + sequence), "uint16"),
        IndustrialMode::OpcUa => ("server", format!("node-{number}"), "double"),
        IndustrialMode::EthernetIp => ("controller", format!("Tag{number}"), "dint"),
        IndustrialMode::Bacnet => (
            "device",
            format!("analog-value:{number}/present-value"),
            "real",
        ),
        IndustrialMode::SiemensS7 => ("plc", format!("DB1.DBW{}", sequence * 2), "uint16"),
        IndustrialMode::OmronFins => ("plc", format!("D{}", 100 + sequence), "uint16"),
        IndustrialMode::MitsubishiMc => ("plc", format!("D{}", 100 + sequence), "uint16"),
    };
    IndustrialSimulatorPointDraft {
        simulation: Default::default(),
        id: format!("point-{number}"),
        device_id: device_id.into(),
        name: format!("Data point {number}"),
        target,
        data_type: data_type.into(),
        value: "0".into(),
        writable: !matches!(mode, IndustrialMode::Iec104 | IndustrialMode::Dlt645),
        enabled: true,
    }
}

fn imported_point_table_preview(
    mode: IndustrialMode,
    points: &[IndustrialSimulatorPointDraft],
) -> String {
    let mut preview = format!(
        "Import {} point definitions into {}?\n\n",
        points.len(),
        mode.label()
    );
    for point in points.iter().take(8) {
        preview.push_str(&format!(
            "- {} - {} ({})\n",
            definition_exchange::preview_text(&point.name),
            definition_exchange::preview_text(&point.target),
            definition_exchange::preview_text(&point.data_type)
        ));
    }
    if points.len() > 8 {
        preview.push_str(&format!("... and {} more\n", points.len() - 8));
    }
    preview.push_str(&format!(
        "\nTarget guidance: {}\n",
        industrial_target_guidance(mode)
    ));
    let warnings = points
        .iter()
        .enumerate()
        .filter_map(|(index, point)| {
            imported_point_target_hint(mode, point).map(|hint| format!("- Row {}: {hint}\n", index + 1))
        })
        .take(4)
        .collect::<String>();
    if !warnings.is_empty() {
        preview.push_str("Potential target issues:\n");
        preview.push_str(&warnings);
    }
    preview.push_str("Existing points are preserved and imported points receive fresh IDs.");
    preview
}

fn industrial_target_guidance(mode: IndustrialMode) -> &'static str {
    match mode {
        IndustrialMode::Snmp => "SNMP agent service unavailable; client reads use numeric OIDs.",
        IndustrialMode::Modbus => {
            "Use holding:100, input:100, coil:0, or discrete:0; input and discrete are read-only."
        }
        IndustrialMode::OpcUa => "Use a node name or a NodeId such as ns=2;s=Temperature.",
        IndustrialMode::EthernetIp => "Use the controller tag name exposed by the selected profile.",
        IndustrialMode::Bacnet => "Use object:instance/property, for example analog-value:1/present-value.",
        IndustrialMode::SiemensS7 => "Use DB1.DBW2, DB1.DBD4, DB1.DBX0.0, or a structured S7 target.",
        IndustrialMode::OmronFins => "Use a symbolic address such as D100 or a typed target such as dm:100:uint16.",
        IndustrialMode::MitsubishiMc => "Use an MC device address such as D100 or M10.",
        IndustrialMode::Iec104 => "Use station:information-object, for example 1:100.",
        IndustrialMode::Dlt645 => "Use meter-address:data-identifier, for example 000000000011:00010000.",
    }
}

fn imported_point_target_hint(
    mode: IndustrialMode,
    point: &IndustrialSimulatorPointDraft,
) -> Option<String> {
    let target = point.target.trim();
    match mode {
        IndustrialMode::Modbus => {
            let Some((area, address)) = target.split_once(':') else {
                return Some("target is missing the Modbus address separator ':'".into());
            };
            let known_area = matches!(
                area.to_ascii_lowercase().as_str(),
                "coil"
                    | "coils"
                    | "discrete"
                    | "discrete-input"
                    | "discrete_inputs"
                    | "input"
                    | "input-register"
                    | "input_registers"
                    | "holding"
                    | "holding-register"
                    | "holding_registers"
            );
            if !known_area {
                return Some(format!("unknown Modbus address space '{area}'"));
            }
            if address.trim().parse::<u16>().is_err() {
                return Some(format!("Modbus address '{address}' is not a u16"));
            }
            if point.writable
                && matches!(
                    area.to_ascii_lowercase().as_str(),
                    "discrete" | "discrete-input" | "discrete_inputs" | "input" | "input-register" | "input_registers"
                )
            {
                return Some("read-only Modbus address space is marked writable".into());
            }
            None
        }
        IndustrialMode::Bacnet if !target.contains('/') => {
            Some("BACnet targets need an object/property separator '/'".into())
        }
        IndustrialMode::Iec104 | IndustrialMode::Dlt645 if !target.contains(':') => {
            Some("target is missing the protocol address separator ':'".into())
        }
        IndustrialMode::SiemensS7
            if !target.contains(':')
                && !target.to_ascii_uppercase().starts_with("DB")
                && !matches!(target.to_ascii_uppercase().as_bytes().first(), Some(b'I' | b'Q' | b'M')) =>
        {
            Some("target does not look like a symbolic or structured S7 address".into())
        }
        _ => None,
    }
}

fn industrial_point_rows_for_export(
    points: &[IndustrialSimulatorPointDraft],
    selected: &std::collections::HashSet<String>,
    selected_only: bool,
) -> Vec<IndustrialSimulatorPointDraft> {
    if !selected_only {
        return points.to_vec();
    }
    points
        .iter()
        .filter(|point| selected.contains(&point.id))
        .cloned()
        .collect()
}

fn unique_industrial_profile_name(
    requested: &str,
    profiles: &[IndustrialSimulatorProfileDraft],
) -> String {
    let base = requested.trim();
    let base = if base.is_empty() {
        "Untitled profile"
    } else {
        base
    };
    if profiles.iter().all(|profile| profile.name != base) {
        return base.to_string();
    }
    (2..)
        .map(|suffix| format!("{base} {suffix}"))
        .find(|candidate| profiles.iter().all(|profile| profile.name != *candidate))
        .expect("a bounded profile list always has another name")
}

fn imported_industrial_profile(
    json: &str,
    mode: IndustrialMode,
    existing: &[IndustrialSimulatorProfileDraft],
) -> Result<IndustrialSimulatorProfileDraft, String> {
    let mut profile = serde_json::from_str::<IndustrialSimulatorProfileDraft>(json)
        .map_err(|error| format!("Invalid industrial profile JSON: {error}"))?;
    if profile.protocol != mode.key() {
        return Err(format!(
            "The imported profile is for {}, not {}",
            profile.protocol,
            mode.key()
        ));
    }
    definitions::validate_points(mode.key(), &profile.points)?;
    for (key, value) in default_industrial_simulator_profile(mode.key()).settings {
        profile.settings.entry(key).or_insert(value);
    }
    profile.id = uuid::Uuid::new_v4().to_string();
    profile.name = unique_industrial_profile_name(&profile.name, existing);
    Ok(profile)
}

fn parse_opcua_value(input: &str, data_type: &str) -> Result<DataValue, String> {
    let input = input.trim();
    match data_type {
        "Boolean" => input
            .parse::<bool>()
            .map(DataValue::Boolean)
            .map_err(|_| "OPC UA Boolean values must be true or false".into()),
        "Int32" => input
            .parse::<i32>()
            .map(|value| DataValue::Signed(i64::from(value)))
            .map_err(|_| "OPC UA Int32 value is out of range".into()),
        "UInt64" => input
            .parse::<u64>()
            .map(DataValue::Unsigned)
            .map_err(|_| "OPC UA UInt64 value must be an unsigned integer".into()),
        "Double" => input
            .parse::<f64>()
            .map(DataValue::Float)
            .map_err(|_| "OPC UA Double value must be a number".into()),
        "String" => Ok(DataValue::Text(input.into())),
        "ByteString" => {
            let bytes = input
                .split([',', ' ', '\n', '\t'])
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(|value| {
                    value.parse::<u8>().map_err(|_| {
                        format!("OPC UA ByteString value '{value}' must be between 0 and 255")
                    })
                })
                .collect::<Result<Vec<_>, _>>()?;
            if bytes.is_empty() {
                Err("Enter at least one byte for an OPC UA ByteString".into())
            } else {
                Ok(DataValue::Bytes(bytes))
            }
        }
        _ => Err(format!("Unsupported OPC UA data type: {data_type}")),
    }
}

fn diagnostics_text(diagnostics: &[rustman_iot_api::DiagnosticEvent]) -> Option<String> {
    if diagnostics.is_empty() {
        return None;
    }
    Some(
        diagnostics
            .iter()
            .map(|event| {
                let direction = match event.direction {
                    DiagnosticDirection::Request => "TX",
                    DiagnosticDirection::Response => "RX",
                    DiagnosticDirection::Event => "EV",
                };
                let bytes = event
                    .raw
                    .iter()
                    .map(|byte| format!("{byte:02X}"))
                    .collect::<Vec<_>>()
                    .join(" ");
                format!("{direction}  {}\n{bytes}", event.summary)
            })
            .collect::<Vec<_>>()
            .join("\n\n"),
    )
}

impl RustmanAppView {
    pub(super) fn copy_industrial_service_endpoint(&mut self, cx: &mut Context<Self>) {
        let address = self.industrial.simulator.as_ref()
            .ok_or_else(|| "Start the service before copying its listening address".to_string())
            .and_then(crate::gui::industrial::service_address::service_address);
        match address {
            Ok(address) => {
                let error = super::rest_actions::copy_generated_request_code(address);
                self.set_local_toast_message(super::rest::clipboard_action_message("service address", error.as_deref()), cx);
            }
            Err(error) => self.set_local_toast_message(error, cx),
        }
    }

    fn current_industrial_profile_draft(
        &self,
        mode: IndustrialMode,
        cx: &Context<Self>,
    ) -> IndustrialSimulatorProfileDraft {
        let profiles = self
            .local_services
            .industrial_profiles
            .get(&mode)
            .expect("every industrial protocol has profiles");
        let index = self
            .local_services
            .active_industrial_profiles
            .get(&mode)
            .copied()
            .unwrap_or(0)
            .min(profiles.len().saturating_sub(1));
        let mut profile = profiles[index].clone();
        let value = |input: &gpui_kit::Entity<InputState>| input.read(cx).value().to_string();
        profile.settings = match mode {
            IndustrialMode::Snmp => return profile,
            IndustrialMode::Dlt645 => self.dlt645_service_settings(cx),
            IndustrialMode::Iec104 => std::collections::BTreeMap::from([
                ("bind".into(), value(&self.industrial.iec104_simulator_bind)),
                (
                    "quality".into(),
                    value(&self.industrial.iec104_station_inputs["quality"]),
                ),
                (
                    "allow_controls".into(),
                    self.industrial.iec104_station_controls.to_string(),
                ),
            ]),
            IndustrialMode::Modbus => std::collections::BTreeMap::from([
                ("bind".into(), value(&self.industrial.simulator_bind_input)),
                (
                    "memory_size".into(),
                    value(&self.industrial.simulator_memory_input),
                ),
                (
                    "response_delay_ms".into(),
                    value(&self.industrial.simulator_delay_input),
                ),
                (
                    "reject_every".into(),
                    value(&self.industrial.simulator_reject_input),
                ),
            ]),
            IndustrialMode::OpcUa => std::collections::BTreeMap::from([
                (
                    "bind".into(),
                    value(&self.industrial.opcua_simulator_bind_input),
                ),
                (
                    "endpoint_path".into(),
                    value(&self.industrial.opcua_simulator_path_input),
                ),
            ]),
            IndustrialMode::EthernetIp => std::collections::BTreeMap::from([(
                "bind".into(),
                value(&self.industrial.ethernet_ip_simulator_bind_input),
            )]),
            IndustrialMode::Bacnet => std::collections::BTreeMap::from([
                (
                    "bind".into(),
                    value(&self.industrial.bacnet_simulator_bind_input),
                ),
                (
                    "device_instance".into(),
                    value(&self.industrial.bacnet_simulator_device_input),
                ),
            ]),
            IndustrialMode::SiemensS7 => std::collections::BTreeMap::from([
                (
                    "bind".into(),
                    value(&self.industrial.s7_simulator_bind_input),
                ),
                (
                    "memory_size".into(),
                    value(&self.industrial.s7_simulator_memory_input),
                ),
                (
                    "max_connections".into(),
                    value(&self.industrial.s7_simulator_connections_input),
                ),
            ]),
            IndustrialMode::OmronFins => std::collections::BTreeMap::from([
                (
                    "bind".into(),
                    value(&self.industrial.fins_simulator_bind_input),
                ),
                (
                    "memory_words".into(),
                    value(&self.industrial.fins_simulator_memory_input),
                ),
                (
                    "max_connections".into(),
                    value(&self.industrial.fins_simulator_connections_input),
                ),
                (
                    "server_node".into(),
                    value(&self.industrial.fins_simulator_node_input),
                ),
                (
                    "word_order".into(),
                    self.industrial.fins_simulator_word_order_select.read(cx)
                        .selected_value().copied().unwrap_or("CDAB").to_string(),
                ),
            ]),
            IndustrialMode::MitsubishiMc => std::collections::BTreeMap::from([
                (
                    "bind".into(),
                    value(&self.industrial.mc_simulator_bind_input),
                ),
                (
                    "memory_points".into(),
                    value(&self.industrial.mc_simulator_memory_input),
                ),
                (
                    "max_connections".into(),
                    value(&self.industrial.mc_simulator_connections_input),
                ),
            ]),
        };
        if mode == IndustrialMode::Modbus {
            profile
                .settings
                .extend(self.industrial.modbus_server_serial.capture(cx).settings());
        }
        profile.points = self
            .local_services
            .industrial_points
            .get(&mode)
            .cloned()
            .unwrap_or_default();
        if mode == self.local_services.active_industrial_kind {
            let candidate = self
                .local_services
                .industrial_profile_name_input
                .read(cx)
                .value()
                .trim()
                .to_string();
            if !candidate.is_empty()
                && profiles
                    .iter()
                    .enumerate()
                    .all(|(candidate_index, profile)| {
                        candidate_index == index || profile.name != candidate
                    })
            {
                profile.name = candidate;
            }
        }
        profile
    }

    fn store_industrial_profile_editor(&mut self, mode: IndustrialMode, cx: &Context<Self>) {
        let profile = self.current_industrial_profile_draft(mode, cx);
        let index = self.local_services.active_industrial_profiles[&mode];
        self.local_services
            .industrial_profiles
            .get_mut(&mode)
            .unwrap()[index] = profile;
    }

    pub(super) fn industrial_profiles_for_session(
        &self,
        cx: &Context<Self>,
    ) -> (
        std::collections::HashMap<String, Vec<IndustrialSimulatorProfileDraft>>,
        std::collections::HashMap<String, String>,
    ) {
        let mut profiles = self.local_services.industrial_profiles.clone();
        for mode in IndustrialMode::SERVICES {
            let index = self.local_services.active_industrial_profiles[&mode];
            profiles.get_mut(&mode).unwrap()[index] =
                self.current_industrial_profile_draft(mode, cx);
        }
        let active = IndustrialMode::SERVICES
            .into_iter()
            .map(|mode| {
                let index = self.local_services.active_industrial_profiles[&mode];
                (mode.key().to_string(), profiles[&mode][index].id.clone())
            })
            .collect();
        (
            profiles
                .into_iter()
                .map(|(mode, profiles)| (mode.key().to_string(), profiles))
                .collect(),
            active,
        )
    }

    fn load_industrial_profile_editor(
        &mut self,
        mode: IndustrialMode,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let profiles = &self.local_services.industrial_profiles[&mode];
        let index = index.min(profiles.len().saturating_sub(1));
        let profile = profiles[index].clone();
        self.local_services
            .active_industrial_profiles
            .insert(mode, index);

        self.refresh_industrial_profile_selector(mode, index, window, cx);
        self.local_services
            .industrial_profile_name_input
            .update(cx, |input, cx| {
                input.set_value(profile.name.clone(), window, cx);
            });

        if mode == IndustrialMode::Modbus {
            self.industrial
                .modbus_server_serial
                .load(&profile.settings, window, cx);
        }
        let mut set_value =
            |input: &gpui_kit::Entity<InputState>, value: String, cx: &mut Context<Self>| {
                input.update(cx, |input, cx| input.set_value(value, window, cx));
            };
        match mode {
            IndustrialMode::Snmp => return,
            IndustrialMode::Modbus => {
                set_value(
                    &self.industrial.simulator_bind_input,
                    profile.setting("bind", "127.0.0.1:0"),
                    cx,
                );
                set_value(
                    &self.industrial.simulator_memory_input,
                    profile.setting("memory_size", "65536"),
                    cx,
                );
                set_value(
                    &self.industrial.simulator_delay_input,
                    profile.setting("response_delay_ms", "0"),
                    cx,
                );
                set_value(
                    &self.industrial.simulator_reject_input,
                    profile.setting("reject_every", ""),
                    cx,
                );
            }
            IndustrialMode::OpcUa => {
                set_value(
                    &self.industrial.opcua_simulator_bind_input,
                    profile.setting("bind", "127.0.0.1:0"),
                    cx,
                );
                set_value(
                    &self.industrial.opcua_simulator_path_input,
                    profile.setting("endpoint_path", "/"),
                    cx,
                );
            }
            IndustrialMode::EthernetIp => set_value(
                &self.industrial.ethernet_ip_simulator_bind_input,
                profile.setting("bind", "127.0.0.1:0"),
                cx,
            ),
            IndustrialMode::Dlt645 => { self.apply_dlt645_service_settings(&profile, window, cx); }
            IndustrialMode::Iec104 => {
                self.industrial.iec104_station_controls =
                    profile.setting("allow_controls", "false") == "true";
                set_value(
                    &self.industrial.iec104_simulator_bind,
                    profile.setting("bind", "127.0.0.1:0"),
                    cx,
                );
                {
                    let key = "quality";
                    set_value(
                        &self.industrial.iec104_station_inputs[key],
                        profile.setting(key, "0"),
                        cx,
                    );
                }
            }
            IndustrialMode::Bacnet => {
                set_value(
                    &self.industrial.bacnet_simulator_bind_input,
                    profile.setting("bind", "127.0.0.1:0"),
                    cx,
                );
                set_value(
                    &self.industrial.bacnet_simulator_device_input,
                    profile.setting("device_instance", "389001"),
                    cx,
                );
            }
            IndustrialMode::SiemensS7 => {
                set_value(
                    &self.industrial.s7_simulator_bind_input,
                    profile.setting("bind", "127.0.0.1:0"),
                    cx,
                );
                set_value(
                    &self.industrial.s7_simulator_memory_input,
                    profile.setting("memory_size", "65536"),
                    cx,
                );
                set_value(
                    &self.industrial.s7_simulator_connections_input,
                    profile.setting("max_connections", "8"),
                    cx,
                );
            }
            IndustrialMode::OmronFins => {
                set_value(
                    &self.industrial.fins_simulator_bind_input,
                    profile.setting("bind", "127.0.0.1:0"),
                    cx,
                );
                set_value(
                    &self.industrial.fins_simulator_memory_input,
                    profile.setting("memory_words", "65536"),
                    cx,
                );
                set_value(
                    &self.industrial.fins_simulator_connections_input,
                    profile.setting("max_connections", "8"),
                    cx,
                );
                set_value(
                    &self.industrial.fins_simulator_node_input,
                    profile.setting("server_node", "1"),
                    cx,
                );
            }
            IndustrialMode::MitsubishiMc => {
                set_value(
                    &self.industrial.mc_simulator_bind_input,
                    profile.setting("bind", "127.0.0.1:0"),
                    cx,
                );
                set_value(
                    &self.industrial.mc_simulator_memory_input,
                    profile.setting("memory_points", "65536"),
                    cx,
                );
                set_value(
                    &self.industrial.mc_simulator_connections_input,
                    profile.setting("max_connections", "8"),
                    cx,
                );
            }
        }

        if mode == IndustrialMode::OmronFins {
            let value = profile.setting("word_order", "CDAB");
            let index = OMRON_FINS_WORD_ORDERS.iter().position(|candidate| *candidate == value);
            self.industrial.fins_simulator_word_order_select.update(cx, |select, cx| {
                select.set_selected_index(index.map(|index| IndexPath::default().row(index)), window, cx);
            });
        }
        self.local_services
            .industrial_points
            .insert(mode, profile.points);
        self.local_services.selected_industrial_points.clear();
        self.sync_industrial_simulator_table(cx);
        if self.local_services.industrial_points[&mode].is_empty() {
            self.local_services.selected_industrial_point = None;
            self.clear_industrial_simulator_point_editor(window, cx);
            self.local_services
                .industrial_points_table
                .update(cx, |table, cx| table.clear_selection(cx));
        } else {
            self.select_industrial_simulator_point(0, window, cx);
            self.local_services
                .industrial_points_table
                .update(cx, |table, cx| { if let Some(index) = table.delegate().source_to_visible(0) { table.set_selected_row(index, cx); } else { table.clear_selection(cx); } });
        }
        self.schedule_gui_session_save(cx);
        cx.notify();
    }

    pub(super) fn select_industrial_simulator_profile(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.local_services.industrial_points_table.read(cx).delegate().editing.is_some() {
            self.set_local_error_message("Submit or cancel the current cell first", cx);
            return;
        }
        if self.modbus_transport_locked(true) {
            self.set_local_error_message("Stop the simulator before changing profiles", cx);
            return;
        }
        let mode = self.local_services.active_industrial_kind;
        let current = self.local_services.active_industrial_profiles[&mode];
        if index == current || index >= self.local_services.industrial_profiles[&mode].len() {
            return;
        }
        self.store_industrial_profile_editor(mode, cx);
        self.load_industrial_profile_editor(mode, index, window, cx);
    }

    pub(super) fn save_industrial_simulator_profile(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.local_services.industrial_points_table.read(cx).delegate().editing.is_some() {
            self.set_local_error_message("Submit or cancel the current cell first", cx);
            return;
        }
        if self.modbus_transport_locked(true) {
            self.set_local_error_message("Stop the simulator before saving its profile", cx);
            return;
        }
        let mode = self.local_services.active_industrial_kind;
        if mode == IndustrialMode::Dlt645 {
            if let Err(error) = self.dlt645_simulator_profile(cx) { self.set_local_error_message(error, cx); return; }
        }
        let name = self
            .local_services
            .industrial_profile_name_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        if name.is_empty() {
            self.set_local_error_message("Industrial profile name cannot be empty", cx);
            return;
        }
        let index = self.local_services.active_industrial_profiles[&mode];
        if self.local_services.industrial_profiles[&mode]
            .iter()
            .enumerate()
            .any(|(candidate, profile)| candidate != index && profile.name == name)
        {
            self.set_local_error_message("Industrial profile names must be unique", cx);
            return;
        }
        self.store_industrial_profile_editor(mode, cx);
        // Saving is not navigation: keep checked rows and unapplied inspector text.
        self.refresh_industrial_profile_selector(mode, index, window, cx);
        self.save_gui_session_now(cx);
    }

    fn refresh_industrial_profile_selector(
        &mut self, mode: IndustrialMode, index: usize, window: &mut Window, cx: &mut Context<Self>,
    ) {
        let labels = self.local_services.industrial_profiles[&mode].iter()
            .map(|profile| profile.name.clone()).collect::<Vec<_>>();
        self.local_services.industrial_profile_select.update(cx, |select, cx| {
            select.set_items(SearchableVec::new(labels), window, cx);
            select.set_selected_index(Some(IndexPath::default().row(index)), window, cx);
        });
    }

    pub(super) fn create_industrial_simulator_profile(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.modbus_transport_locked(true) {
            self.set_local_error_message("Stop the simulator before creating a profile", cx);
            return;
        }
        let mode = self.local_services.active_industrial_kind;
        self.store_industrial_profile_editor(mode, cx);
        let profiles = self
            .local_services
            .industrial_profiles
            .get_mut(&mode)
            .unwrap();
        let mut profile = default_industrial_simulator_profile(mode.key());
        profile.id = uuid::Uuid::new_v4().to_string();
        profile.name =
            unique_industrial_profile_name(&format!("New {} profile", mode.label()), profiles);
        profiles.push(profile);
        let index = profiles.len() - 1;
        self.load_industrial_profile_editor(mode, index, window, cx);
        self.set_local_toast_message(format!("Created {} profile", mode.label()), cx);
    }

    pub(super) fn duplicate_industrial_simulator_profile(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.modbus_transport_locked(true) {
            self.set_local_error_message("Stop the simulator before duplicating a profile", cx);
            return;
        }
        let mode = self.local_services.active_industrial_kind;
        self.store_industrial_profile_editor(mode, cx);
        let index = self.local_services.active_industrial_profiles[&mode];
        let profiles = self
            .local_services
            .industrial_profiles
            .get_mut(&mode)
            .unwrap();
        let mut profile = profiles[index].clone();
        profile.id = uuid::Uuid::new_v4().to_string();
        profile.name = unique_industrial_profile_name(&format!("{} copy", profile.name), profiles);
        profiles.push(profile);
        let index = profiles.len() - 1;
        self.load_industrial_profile_editor(mode, index, window, cx);
        self.set_local_toast_message("Industrial profile duplicated", cx);
    }

    pub(super) fn delete_industrial_simulator_profile(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.modbus_transport_locked(true) {
            self.set_local_error_message("Stop the simulator before deleting a profile", cx);
            return;
        }
        let mode = self.local_services.active_industrial_kind;
        let profiles = self
            .local_services
            .industrial_profiles
            .get_mut(&mode)
            .unwrap();
        if profiles.len() == 1 {
            self.set_local_error_message("Each protocol must keep at least one profile", cx);
            return;
        }
        let index = self.local_services.active_industrial_profiles[&mode];
        let removed = profiles.remove(index);
        let next = index.min(profiles.len() - 1);
        self.load_industrial_profile_editor(mode, next, window, cx);
        self.set_local_toast_message(format!("Deleted {}", removed.name), cx);
    }

    pub(super) fn reset_industrial_simulator_profile(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.modbus_transport_locked(true) {
            self.set_local_error_message("Stop the simulator before resetting its profile", cx);
            return;
        }
        let mode = self.local_services.active_industrial_kind;
        let index = self.local_services.active_industrial_profiles[&mode];
        let current = self.local_services.industrial_profiles[&mode][index].clone();
        let mut reset = default_industrial_simulator_profile(mode.key());
        reset.id = current.id;
        reset.name = current.name;
        self.local_services
            .industrial_profiles
            .get_mut(&mode)
            .unwrap()[index] = reset;
        self.load_industrial_profile_editor(mode, index, window, cx);
        self.set_local_toast_message("Industrial profile reset to defaults", cx);
    }

    #[cfg(feature = "clipboard")]
    pub(super) fn export_industrial_simulator_profile(&mut self, cx: &mut Context<Self>) {
        let mode = self.local_services.active_industrial_kind;
        self.store_industrial_profile_editor(mode, cx);
        let index = self.local_services.active_industrial_profiles[&mode];
        let profile = &self.local_services.industrial_profiles[&mode][index];
        let result = serde_json::to_string_pretty(profile)
            .map_err(|error| error.to_string())
            .and_then(|json| {
                arboard::Clipboard::new()
                    .map_err(|error| error.to_string())?
                    .set_text(json)
                    .map_err(|error| error.to_string())
            });
        match result {
            Ok(()) => self.set_local_toast_message("Copied industrial profile JSON", cx),
            Err(error) => self.set_local_error_message(
                format!("Could not export industrial profile: {error}"),
                cx,
            ),
        }
    }

    #[cfg(not(feature = "clipboard"))]
    pub(super) fn export_industrial_simulator_profile(&mut self, cx: &mut Context<Self>) {
        self.set_local_error_message("Clipboard support is disabled", cx);
    }

    #[cfg(feature = "clipboard")]
    pub(super) fn import_industrial_simulator_profile(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.modbus_transport_locked(true) {
            self.set_local_error_message("Stop the simulator before importing a profile", cx);
            return;
        }
        let json = match arboard::Clipboard::new().and_then(|mut clipboard| clipboard.get_text()) {
            Ok(json) => json,
            Err(error) => {
                self.set_local_error_message(
                    format!("Could not read industrial profile JSON: {error}"),
                    cx,
                );
                return;
            }
        };
        let mode = self.local_services.active_industrial_kind;
        let scope = self.industrial_point_scope(cx);
        if let Err(error) = self.check_service_point_action_scope(&scope, cx) { self.set_local_error_message(error, cx); return; }
        let profile = match imported_industrial_profile(&json, mode, &self.local_services.industrial_profiles[&mode]) {
            Ok(profile) => profile,
            Err(error) => { self.set_local_error_message(error, cx); return; }
        };
        let mut candidate = self.gui_session_data(cx);
        candidate.local_services.industrial_profiles.entry(mode.key().into()).or_default().push(profile.clone());
        candidate.local_services.active_industrial_profiles.insert(mode.key().into(), profile.id.clone());
        candidate.local_services.industrial_points.insert(mode.key().into(), profile.points.clone());
        let result = self.workspaces.identity().ok_or_else(|| "Wait for the workspace to finish loading".to_string())
            .and_then(|(id, _)| crate::gui::native_session::preflight_session(id, &candidate).map_err(|e| e.to_string()));
        if let Err(error) = result { self.set_local_error_message(error, cx); return; }
        self.store_industrial_profile_editor(mode, cx);
        let profiles = self.local_services.industrial_profiles.get_mut(&mode).unwrap();
        profiles.push(profile);
        let index = profiles.len() - 1;
        self.load_industrial_profile_editor(mode, index, window, cx);
        self.set_local_toast_message("Imported industrial profile from clipboard", cx);
    }

    #[cfg(not(feature = "clipboard"))]
    pub(super) fn import_industrial_simulator_profile(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_local_error_message("Clipboard support is disabled", cx);
    }

    pub(super) fn set_local_industrial_mode(
        &mut self,
        mode: IndustrialMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.industrial.snmp_service.read(cx).editing(cx) {
            self.set_local_error_message("Submit or cancel the current SNMP service cell first", cx);
            return;
        }
        if self.local_services.industrial_points_table.read(cx).delegate().editing.is_some() {
            self.set_local_error_message("Submit or cancel the current cell first", cx);
            return;
        }
        if mode == self.local_services.active_industrial_kind {
            return;
        }
        if self.modbus_transport_locked(true) {
            self.set_local_error_message("Stop the simulator before changing protocols", cx);
            return;
        }
        let previous = self.local_services.active_industrial_kind;
        if previous != IndustrialMode::Snmp { self.store_industrial_profile_editor(previous, cx); }
        self.local_services.active_industrial_kind = mode;
        if mode == IndustrialMode::Snmp { cx.notify(); return; }
        let index = self.local_services.active_industrial_profiles[&mode];
        self.load_industrial_profile_editor(mode, index, window, cx);
    }

    pub(super) fn select_industrial_simulator_point(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mode = self.local_services.active_industrial_kind;
        let Some(point) = self
            .local_services
            .industrial_points
            .get(&mode)
            .and_then(|points| points.get(index))
            .cloned()
        else {
            return;
        };
        self.local_services.selected_industrial_point = Some(index);
        self.local_services.simulation.load_rule(&point.simulation, window, cx);
        for (input, value) in [
            (
                &self.local_services.industrial_point_device_input,
                point.device_id,
            ),
            (&self.local_services.industrial_point_name_input, point.name),
            (
                &self.local_services.industrial_point_target_input,
                point.target,
            ),
            (
                &self.local_services.industrial_point_type_input,
                point.data_type,
            ),
            (
                &self.local_services.industrial_point_value_input,
                point.value,
            ),
        ] {
            input.update(cx, |input, cx| input.set_value(value, window, cx));
        }
        self.local_services
            .industrial_point_access_select
            .update(cx, |select, cx| {
                select.set_selected_index(
                    Some(IndexPath::default().row(usize::from(!point.writable))),
                    window,
                    cx,
                );
            });
        self.local_services.industrial_point_enabled = point.enabled;
        cx.notify();
    }

}
