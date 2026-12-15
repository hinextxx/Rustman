mod bindings;
mod connections;

use crate::gui::i18n::LocalizedPlaceholder as _;
use crate::gui::views::app_view::modbus_transport::ModbusTransportFields;
use crate::gui::views::app_view::{
    active_industrial_profile,
    state::{IndustrialLogEntry, IndustrialMode, IndustrialOperationMode},
    RustmanAppView, BACNET_DATA_TYPES, BACNET_OBJECT_TYPES, BACNET_PROPERTIES,
    ETHERNET_IP_DATA_TYPES, MITSUBISHI_MC_DATA_TYPES, MITSUBISHI_MC_PROFILES, MODBUS_AREAS,
    OMRON_FINS_AREAS, OMRON_FINS_DATA_TYPES, OMRON_FINS_WORD_ORDERS, OPCUA_DATA_TYPES,
    SIEMENS_S7_AREAS, SIEMENS_S7_CONNECTION_TYPES, SIEMENS_S7_DATA_TYPES,
};
use crate::gui::{
    industrial::IndustrialRuntimeHandle,
    session::{GuiSessionData, IndustrialSimulatorProfileDraft},
};
use gpui_kit::component::{
    input::InputState,
    select::{SearchableVec, SelectState},
    IndexPath,
};
use gpui_kit::{AppContext, Context, Entity, ScrollHandle, Subscription, Window};
use std::collections::{HashMap, VecDeque};

#[derive(Clone)]
pub(in crate::gui::views::app_view) struct IndustrialOperationResult {
    pub description: String,
    pub value: String,
    pub retained: bool,
}

pub(in crate::gui::views::app_view) struct IndustrialState {
    pub(in crate::gui::views::app_view) batch_write: Option<super::super::batch_write::BatchSession>,
    pub(in crate::gui::views::app_view) value_baseline: Option<super::super::acquired_values::Baseline>,
    pub(in crate::gui::views::app_view) monitor:
        Entity<super::super::opcua_monitor::OpcUaMonitorView>,
    pub(in crate::gui::views::app_view) points: Entity<super::super::point_lists::PointListsView>,
    pub(in crate::gui::views::app_view) bacnet:
        Entity<super::super::bacnet_workspace::BacnetWorkspaceView>,
    pub(in crate::gui::views::app_view) bacnet_visible: bool,
    pub(in crate::gui::views::app_view) iec104:
        Entity<super::super::iec104_workspace::Iec104WorkspaceView>,
    pub(in crate::gui::views::app_view) dlt645: Entity<super::super::dlt645_workspace::Dlt645WorkspaceView>,
    pub(in crate::gui::views::app_view) dlt645_runtime: crate::gui::industrial::dlt645::Handle,
    pub(in crate::gui::views::app_view) snmp: Entity<super::super::snmp_workspace::SnmpWorkspaceView>,
    pub(in crate::gui::views::app_view) snmp_runtime: crate::gui::industrial::snmp::Handle,
    pub(in crate::gui::views::app_view) snmp_service: Entity<super::super::snmp_service::SnmpServiceView>,
    pub(in crate::gui::views::app_view) snmp_service_runtime: crate::gui::industrial::snmp_service::Handle,
    pub(in crate::gui::views::app_view) snmp_receiver: Entity<super::super::snmp_receiver::SnmpReceiverView>,
    pub(in crate::gui::views::app_view) snmp_receiver_runtime: crate::gui::industrial::snmp_receiver::Handle,
    pub(in crate::gui::views::app_view) snmp_service_tab: usize,
    pub(in crate::gui::views::app_view) snmp_sender: Entity<super::super::snmp_sender::SnmpSenderView>,
    pub(in crate::gui::views::app_view) snmp_sender_runtime: crate::gui::industrial::snmp_sender::Handle,
    pub(in crate::gui::views::app_view) dlt645_service_connection: super::super::dlt645_workspace::connection::ConnectionFields,
    pub(in crate::gui::views::app_view) dlt645_service_inputs: std::collections::BTreeMap<&'static str, Entity<InputState>>,
    pub(in crate::gui::views::app_view) iec104_simulator_bind: Entity<InputState>,
    pub(in crate::gui::views::app_view) iec104_station_controls: bool,
    pub(in crate::gui::views::app_view) iec104_station_inputs:
        std::collections::BTreeMap<&'static str, Entity<InputState>>,
    pub(in crate::gui::views::app_view) points_visible: bool,
    pub(in crate::gui::views::app_view) monitor_visible: bool,
    pub(in crate::gui::views::app_view) monitor_log_expanded: [bool; 2],
    pub(in crate::gui::views::app_view) opcua_security: std::collections::BTreeMap<String, String>,
    pub(in crate::gui::views::app_view) modbus_serial: ModbusTransportFields,
    pub(in crate::gui::views::app_view) modbus_server_serial: ModbusTransportFields,
    _subscriptions: Vec<Subscription>,
    pub(in crate::gui::views::app_view) runtime: IndustrialRuntimeHandle,
    pub(in crate::gui::views::app_view) mode: IndustrialMode,
    pub(in crate::gui::views::app_view) operation_mode: IndustrialOperationMode,
    pub(in crate::gui::views::app_view) backend_ready: bool,
    pub(in crate::gui::views::app_view) connected: bool,
    pub(in crate::gui::views::app_view) connected_protocol: Option<rustman_iot_api::ProtocolId>,
    pub(in crate::gui::views::app_view) operation_pending: bool,
    pub(in crate::gui::views::app_view) service_pending: bool,
    pub(in crate::gui::views::app_view) simulator: Option<rustman_iot_api::SimulatorInfo>,
    pub(in crate::gui::views::app_view) host_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) port_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) unit_id_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) timeout_input: Entity<InputState>,
    client_timeouts: HashMap<IndustrialMode, Entity<InputState>>,
    pub(in crate::gui::views::app_view) area_select:
        Entity<SelectState<SearchableVec<&'static str>>>,
    pub(in crate::gui::views::app_view) address_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) quantity_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) values_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) simulator_bind_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) simulator_memory_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) simulator_delay_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) simulator_reject_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) opcua_host_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) opcua_port_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) opcua_path_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) opcua_username_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) opcua_password_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) opcua_node_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) opcua_data_type_select:
        Entity<SelectState<SearchableVec<&'static str>>>,
    pub(in crate::gui::views::app_view) opcua_value_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) opcua_simulator_bind_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) opcua_simulator_path_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) ethernet_ip_host_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) ethernet_ip_port_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) ethernet_ip_tag_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) ethernet_ip_data_type_select:
        Entity<SelectState<SearchableVec<&'static str>>>,
    pub(in crate::gui::views::app_view) ethernet_ip_value_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) ethernet_ip_simulator_bind_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) bacnet_host_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) bacnet_port_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) bacnet_object_type_select:
        Entity<SelectState<SearchableVec<&'static str>>>,
    pub(in crate::gui::views::app_view) bacnet_instance_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) bacnet_property_select:
        Entity<SelectState<SearchableVec<&'static str>>>,
    pub(in crate::gui::views::app_view) bacnet_data_type_select:
        Entity<SelectState<SearchableVec<&'static str>>>,
    pub(in crate::gui::views::app_view) bacnet_value_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) bacnet_priority_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) bacnet_simulator_bind_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) bacnet_simulator_device_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) s7_host_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) s7_port_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) s7_rack_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) s7_slot_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) s7_connection_type_select:
        Entity<SelectState<SearchableVec<&'static str>>>,
    pub(in crate::gui::views::app_view) s7_area_select:
        Entity<SelectState<SearchableVec<&'static str>>>,
    pub(in crate::gui::views::app_view) s7_db_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) s7_offset_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) s7_bit_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) s7_data_type_select:
        Entity<SelectState<SearchableVec<&'static str>>>,
    pub(in crate::gui::views::app_view) s7_quantity_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) s7_value_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) s7_simulator_bind_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) s7_simulator_memory_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) s7_simulator_connections_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) fins_host_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) fins_port_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) fins_source_node_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) fins_destination_node_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) fins_unit_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) fins_word_order_select:
        Entity<SelectState<SearchableVec<&'static str>>>,
    pub(in crate::gui::views::app_view) fins_area_select:
        Entity<SelectState<SearchableVec<&'static str>>>,
    pub(in crate::gui::views::app_view) fins_bank_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) fins_address_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) fins_bit_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) fins_data_type_select:
        Entity<SelectState<SearchableVec<&'static str>>>,
    pub(in crate::gui::views::app_view) fins_quantity_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) fins_value_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) fins_simulator_bind_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) fins_simulator_memory_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) fins_simulator_connections_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) fins_simulator_node_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) fins_simulator_word_order_select:
        Entity<SelectState<SearchableVec<&'static str>>>,
    pub(in crate::gui::views::app_view) mc_host_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) mc_port_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) mc_profile_select:
        Entity<SelectState<SearchableVec<&'static str>>>,
    pub(in crate::gui::views::app_view) mc_network_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) mc_station_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) mc_module_io_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) mc_multidrop_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) mc_address_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) mc_data_type_select:
        Entity<SelectState<SearchableVec<&'static str>>>,
    pub(in crate::gui::views::app_view) mc_quantity_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) mc_value_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) mc_simulator_bind_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) mc_simulator_memory_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) mc_simulator_connections_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) logs: [VecDeque<IndustrialLogEntry>; 2],
    pub(in crate::gui::views::app_view) log_scroll: [ScrollHandle; 2],
    pub(in crate::gui::views::app_view) last_result: Option<IndustrialOperationResult>,
    pub(in crate::gui::views::app_view) status_errors: [Option<String>; 2],
}

impl IndustrialState {
    pub(in crate::gui::views::app_view) fn new(
        industrial_runtime: IndustrialRuntimeHandle,
        persisted_session: &GuiSessionData,
        industrial_profiles: &HashMap<IndustrialMode, Vec<IndustrialSimulatorProfileDraft>>,
        active_industrial_profiles: &HashMap<IndustrialMode, usize>,
        _window: &mut Window,
        cx: &mut Context<RustmanAppView>,
    ) -> Self {
        let connections = &persisted_session.workspace.industrial_connections;
        let client_timeouts = [
            (IndustrialMode::OpcUa, &connections.opcua.timeout_ms),
            (IndustrialMode::EthernetIp, &connections.ethernet_ip.timeout_ms),
            (IndustrialMode::Bacnet, &connections.bacnet.timeout_ms),
            (IndustrialMode::SiemensS7, &connections.s7.timeout_ms),
            (IndustrialMode::OmronFins, &connections.fins.timeout_ms),
            (IndustrialMode::MitsubishiMc, &connections.mc.timeout_ms),
        ].into_iter().map(|(mode, value)| (mode, cx.new(|cx| InputState::new(_window, cx).default_value(value.clone())))).collect();
        let simulator_setting = |mode, key, fallback| {
            active_industrial_profile(industrial_profiles, active_industrial_profiles, mode)
                .setting(key, fallback)
        };

        let client_setting = |key: &str, fallback: &str| {
            persisted_session
                .workspace
                .modbus_serial
                .get(key)
                .cloned()
                .unwrap_or_else(|| fallback.into())
        };
        let industrial_host_input = cx.new(|cx| {
            InputState::new(_window, cx)
                .default_value(client_setting("tcp_host", "127.0.0.1"))
                .localized_placeholder("Device host", _window, cx)
        });
        let industrial_port_input = cx.new(|cx| {
            InputState::new(_window, cx)
                .default_value(client_setting("tcp_port", "502"))
                .placeholder("502")
        });
        let industrial_unit_id_input = cx.new(|cx| {
            InputState::new(_window, cx)
                .default_value(client_setting("unit_id", "1"))
                .placeholder("1")
        });
        let industrial_timeout_input = cx.new(|cx| {
            InputState::new(_window, cx)
                .default_value(client_setting("timeout_ms", "3000"))
                .placeholder("3000")
        });
        let industrial_area_select = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(MODBUS_AREAS.to_vec()),
                Some(IndexPath::default().row(0)),
                _window,
                cx,
            )
        });
        let industrial_address_input = cx.new(|cx| {
            InputState::new(_window, cx)
                .default_value("0")
                .placeholder("0")
        });
        let industrial_quantity_input = cx.new(|cx| {
            InputState::new(_window, cx)
                .default_value("1")
                .placeholder("1")
        });
        let industrial_values_input = cx.new(|cx| {
            InputState::new(_window, cx)
                .default_value("0")
                .placeholder("10, 20, 30")
        });
        let industrial_simulator_bind_input = cx.new(|cx| {
            InputState::new(_window, cx)
                .default_value(simulator_setting(
                    IndustrialMode::Modbus,
                    "bind",
                    "127.0.0.1:0",
                ))
                .placeholder("127.0.0.1:0")
        });
        let industrial_simulator_memory_input = cx.new(|cx| {
            InputState::new(_window, cx)
                .default_value(simulator_setting(
                    IndustrialMode::Modbus,
                    "memory_size",
                    "65536",
                ))
                .placeholder("65536")
        });
        let industrial_simulator_delay_input = cx.new(|cx| {
            InputState::new(_window, cx)
                .default_value(simulator_setting(
                    IndustrialMode::Modbus,
                    "response_delay_ms",
                    "0",
                ))
                .placeholder("0")
        });
        let industrial_simulator_reject_input = cx.new(|cx| {
            InputState::new(_window, cx)
                .default_value(simulator_setting(
                    IndustrialMode::Modbus,
                    "reject_every",
                    "",
                ))
                .localized_placeholder("Disabled", _window, cx)
        });
        let industrial_opcua_host_input = cx.new(|cx| {
            InputState::new(_window, cx)
                .default_value(connections.opcua.host.clone())
                .localized_placeholder("OPC UA host", _window, cx)
        });
        let industrial_opcua_port_input = cx.new(|cx| {
            InputState::new(_window, cx)
                .default_value(connections.opcua.port.clone())
                .placeholder("4840")
        });
        let industrial_opcua_path_input = cx.new(|cx| {
            InputState::new(_window, cx)
                .default_value(connections.opcua.path.clone())
                .placeholder("/")
        });
        let industrial_opcua_username_input =
            cx.new(|cx| InputState::new(_window, cx).localized_placeholder("Anonymous", _window, cx));
        let industrial_opcua_password_input = cx.new(|cx| {
            InputState::new(_window, cx)
                .localized_placeholder("Password", _window, cx)
                .masked(true)
        });
        let industrial_opcua_node_input = cx.new(|cx| {
            InputState::new(_window, cx)
                .default_value("ns=2;s=counter")
                .placeholder("ns=2;s=temperature")
        });
        let industrial_opcua_data_type_select = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(OPCUA_DATA_TYPES.to_vec()),
                Some(IndexPath::default().row(2)),
                _window,
                cx,
            )
        });
        let industrial_opcua_value_input = cx.new(|cx| {
            InputState::new(_window, cx)
                .default_value("0")
                .localized_placeholder("Value", _window, cx)
        });
        let industrial_opcua_simulator_bind_input = cx.new(|cx| {
            InputState::new(_window, cx)
                .default_value(simulator_setting(
                    IndustrialMode::OpcUa,
                    "bind",
                    "127.0.0.1:0",
                ))
                .placeholder("127.0.0.1:0")
        });
        let industrial_opcua_simulator_path_input = cx.new(|cx| {
            InputState::new(_window, cx)
                .default_value(simulator_setting(
                    IndustrialMode::OpcUa,
                    "endpoint_path",
                    "/",
                ))
                .placeholder("/")
        });
        let industrial_ethernet_ip_host_input = cx.new(|cx| {
            InputState::new(_window, cx)
                .default_value(connections.ethernet_ip.host.clone())
                .localized_placeholder("Controller host", _window, cx)
        });
        let industrial_ethernet_ip_port_input = cx.new(|cx| {
            InputState::new(_window, cx)
                .default_value(connections.ethernet_ip.port.clone())
                .placeholder("44818")
        });
        let industrial_ethernet_ip_tag_input = cx.new(|cx| {
            InputState::new(_window, cx)
                .default_value("Counter")
                .placeholder("Program:Main.TagName")
        });
        let industrial_ethernet_ip_data_type_select = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(ETHERNET_IP_DATA_TYPES.to_vec()),
                Some(IndexPath::default().row(3)),
                _window,
                cx,
            )
        });
        let industrial_ethernet_ip_value_input = cx.new(|cx| {
            InputState::new(_window, cx)
                .default_value("0")
                .localized_placeholder("Value", _window, cx)
        });
        let industrial_ethernet_ip_simulator_bind_input = cx.new(|cx| {
            InputState::new(_window, cx)
                .default_value(simulator_setting(
                    IndustrialMode::EthernetIp,
                    "bind",
                    "127.0.0.1:0",
                ))
                .placeholder("127.0.0.1:0")
        });
        let industrial_bacnet_host_input = cx.new(|cx| {
            InputState::new(_window, cx)
                .default_value(connections.bacnet.host.clone())
                .localized_placeholder("BACnet device IPv4 address", _window, cx)
        });
        let industrial_bacnet_port_input = cx.new(|cx| {
            InputState::new(_window, cx)
                .default_value(connections.bacnet.port.clone())
                .placeholder("47808")
        });
        let industrial_bacnet_object_type_select = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(BACNET_OBJECT_TYPES.to_vec()),
                Some(IndexPath::default().row(0)),
                _window,
                cx,
            )
        });
        let industrial_bacnet_instance_input = cx.new(|cx| {
            InputState::new(_window, cx)
                .default_value("1")
                .placeholder("1")
        });
        let industrial_bacnet_property_select = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(BACNET_PROPERTIES.to_vec()),
                Some(IndexPath::default().row(0)),
                _window,
                cx,
            )
        });
        let industrial_bacnet_data_type_select = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(BACNET_DATA_TYPES.to_vec()),
                Some(IndexPath::default().row(0)),
                _window,
                cx,
            )
        });
        let industrial_bacnet_value_input = cx.new(|cx| {
            InputState::new(_window, cx)
                .default_value("21.5")
                .localized_placeholder("Property value", _window, cx)
        });
        let industrial_bacnet_priority_input = cx.new(|cx| {
            InputState::new(_window, cx)
                .default_value("16")
                .placeholder("16")
        });
        let industrial_bacnet_simulator_bind_input = cx.new(|cx| {
            InputState::new(_window, cx)
                .default_value(simulator_setting(
                    IndustrialMode::Bacnet,
                    "bind",
                    "127.0.0.1:0",
                ))
                .placeholder("127.0.0.1:0")
        });
        let industrial_bacnet_simulator_device_input = cx.new(|cx| {
            InputState::new(_window, cx)
                .default_value(simulator_setting(
                    IndustrialMode::Bacnet,
                    "device_instance",
                    "389001",
                ))
                .placeholder("389001")
        });
        let industrial_s7_host_input = cx.new(|cx| {
            InputState::new(_window, cx)
                .default_value(connections.s7.host.clone())
                .localized_placeholder("PLC host", _window, cx)
        });
        let industrial_s7_port_input = cx.new(|cx| {
            InputState::new(_window, cx)
                .default_value(connections.s7.port.clone())
                .placeholder("102")
        });
        let industrial_s7_rack_input = cx.new(|cx| {
            InputState::new(_window, cx)
                .default_value(connections.s7.rack.clone())
                .placeholder("0")
        });
        let industrial_s7_slot_input = cx.new(|cx| {
            InputState::new(_window, cx)
                .default_value(connections.s7.slot.clone())
                .placeholder("2")
        });
        let industrial_s7_connection_type_select = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(SIEMENS_S7_CONNECTION_TYPES.to_vec()),
                SIEMENS_S7_CONNECTION_TYPES.iter().position(|value| *value == connections.s7.connection_type).map(|index| IndexPath::default().row(index)),
                _window,
                cx,
            )
        });
        let industrial_s7_area_select = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(SIEMENS_S7_AREAS.to_vec()),
                Some(IndexPath::default().row(0)),
                _window,
                cx,
            )
        });
        let industrial_s7_db_input = cx.new(|cx| {
            InputState::new(_window, cx)
                .default_value("1")
                .placeholder("1")
        });
        let industrial_s7_offset_input = cx.new(|cx| {
            InputState::new(_window, cx)
                .default_value("2")
                .placeholder("0")
        });
        let industrial_s7_bit_input = cx.new(|cx| {
            InputState::new(_window, cx)
                .default_value("0")
                .placeholder("0")
        });
        let industrial_s7_data_type_select = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(SIEMENS_S7_DATA_TYPES.to_vec()),
                Some(IndexPath::default().row(2)),
                _window,
                cx,
            )
        });
        let industrial_s7_quantity_input = cx.new(|cx| {
            InputState::new(_window, cx)
                .default_value("1")
                .placeholder("1")
        });
        let industrial_s7_value_input = cx.new(|cx| {
            InputState::new(_window, cx)
                .default_value("1234")
                .localized_placeholder("Value", _window, cx)
        });
        let industrial_s7_simulator_bind_input = cx.new(|cx| {
            InputState::new(_window, cx)
                .default_value(simulator_setting(
                    IndustrialMode::SiemensS7,
                    "bind",
                    "127.0.0.1:0",
                ))
                .placeholder("127.0.0.1:0")
        });
        let industrial_s7_simulator_memory_input = cx.new(|cx| {
            InputState::new(_window, cx)
                .default_value(simulator_setting(
                    IndustrialMode::SiemensS7,
                    "memory_size",
                    "65536",
                ))
                .placeholder("65536")
        });
        let industrial_s7_simulator_connections_input = cx.new(|cx| {
            InputState::new(_window, cx)
                .default_value(simulator_setting(
                    IndustrialMode::SiemensS7,
                    "max_connections",
                    "8",
                ))
                .placeholder("8")
        });
        let industrial_fins_host_input = cx.new(|cx| {
            InputState::new(_window, cx)
                .default_value(connections.fins.host.clone())
                .localized_placeholder("PLC host", _window, cx)
        });
        let industrial_fins_port_input = cx.new(|cx| {
            InputState::new(_window, cx)
                .default_value(connections.fins.port.clone())
                .placeholder("9600")
        });
        let industrial_fins_source_node_input = cx.new(|cx| {
            InputState::new(_window, cx)
                .default_value(connections.fins.source_node.clone())
                .placeholder("11")
        });
        let industrial_fins_destination_node_input = cx.new(|cx| {
            InputState::new(_window, cx)
                .default_value(connections.fins.destination_node.clone())
                .placeholder("1")
        });
        let industrial_fins_unit_input = cx.new(|cx| {
            InputState::new(_window, cx)
                .default_value(connections.fins.unit.clone())
                .placeholder("0")
        });
        let industrial_fins_word_order_select = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(OMRON_FINS_WORD_ORDERS.to_vec()),
                OMRON_FINS_WORD_ORDERS.iter().position(|value| *value == connections.fins.word_order).map(|index| IndexPath::default().row(index)),
                _window,
                cx,
            )
        });
        let industrial_fins_area_select = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(OMRON_FINS_AREAS.to_vec()),
                Some(IndexPath::default().row(0)),
                _window,
                cx,
            )
        });
        let industrial_fins_bank_input = cx.new(|cx| {
            InputState::new(_window, cx)
                .default_value("0")
                .placeholder("0")
        });
        let industrial_fins_address_input = cx.new(|cx| {
            InputState::new(_window, cx)
                .default_value("100")
                .placeholder("100")
        });
        let industrial_fins_bit_input = cx.new(|cx| {
            InputState::new(_window, cx)
                .default_value("0")
                .placeholder("0")
        });
        let industrial_fins_data_type_select = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(OMRON_FINS_DATA_TYPES.to_vec()),
                Some(IndexPath::default().row(1)),
                _window,
                cx,
            )
        });
        let industrial_fins_quantity_input = cx.new(|cx| {
            InputState::new(_window, cx)
                .default_value("1")
                .placeholder("1")
        });
        let industrial_fins_value_input = cx.new(|cx| {
            InputState::new(_window, cx)
                .default_value("1234")
                .localized_placeholder("Value", _window, cx)
        });
        let industrial_fins_simulator_bind_input = cx.new(|cx| {
            InputState::new(_window, cx)
                .default_value(simulator_setting(
                    IndustrialMode::OmronFins,
                    "bind",
                    "127.0.0.1:0",
                ))
                .placeholder("127.0.0.1:0")
        });
        let industrial_fins_simulator_memory_input = cx.new(|cx| {
            InputState::new(_window, cx)
                .default_value(simulator_setting(
                    IndustrialMode::OmronFins,
                    "memory_words",
                    "65536",
                ))
                .placeholder("65536")
        });
        let industrial_fins_simulator_connections_input = cx.new(|cx| {
            InputState::new(_window, cx)
                .default_value(simulator_setting(
                    IndustrialMode::OmronFins,
                    "max_connections",
                    "8",
                ))
                .placeholder("8")
        });
        let industrial_fins_simulator_node_input = cx.new(|cx| {
            InputState::new(_window, cx)
                .default_value(simulator_setting(
                    IndustrialMode::OmronFins,
                    "server_node",
                    "1",
                ))
                .placeholder("1")
        });
        let industrial_fins_simulator_word_order_select = cx.new(|cx| {
            let value = simulator_setting(IndustrialMode::OmronFins, "word_order", "CDAB");
            SelectState::new(
                SearchableVec::new(OMRON_FINS_WORD_ORDERS.to_vec()),
                OMRON_FINS_WORD_ORDERS.iter().position(|candidate| *candidate == value)
                    .map(|index| IndexPath::default().row(index)),
                _window,
                cx,
            )
        });
        let industrial_mc_host_input = cx.new(|cx| {
            InputState::new(_window, cx)
                .default_value(connections.mc.host.clone())
                .localized_placeholder("PLC host", _window, cx)
        });
        let industrial_mc_port_input = cx.new(|cx| {
            InputState::new(_window, cx)
                .default_value(connections.mc.port.clone())
                .placeholder("1025")
        });
        let industrial_mc_profile_select = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(MITSUBISHI_MC_PROFILES.to_vec()),
                MITSUBISHI_MC_PROFILES.iter().position(|value| *value == connections.mc.profile).map(|index| IndexPath::default().row(index)),
                _window,
                cx,
            )
        });
        let industrial_mc_network_input = cx.new(|cx| {
            InputState::new(_window, cx)
                .default_value(connections.mc.network.clone())
                .placeholder("0")
        });
        let industrial_mc_station_input = cx.new(|cx| {
            InputState::new(_window, cx)
                .default_value(connections.mc.station.clone())
                .placeholder("255")
        });
        let industrial_mc_module_io_input = cx.new(|cx| {
            InputState::new(_window, cx)
                .default_value(connections.mc.module_io.clone())
                .placeholder("0x03FF")
        });
        let industrial_mc_multidrop_input = cx.new(|cx| {
            InputState::new(_window, cx)
                .default_value(connections.mc.multidrop.clone())
                .placeholder("0")
        });
        let industrial_mc_address_input = cx.new(|cx| {
            InputState::new(_window, cx)
                .default_value("D100")
                .placeholder("D100")
        });
        let industrial_mc_data_type_select = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(MITSUBISHI_MC_DATA_TYPES.to_vec()),
                Some(IndexPath::default().row(1)),
                _window,
                cx,
            )
        });
        let industrial_mc_quantity_input = cx.new(|cx| {
            InputState::new(_window, cx)
                .default_value("1")
                .placeholder("1")
        });
        let industrial_mc_value_input = cx.new(|cx| {
            InputState::new(_window, cx)
                .default_value("1234")
                .localized_placeholder("Value", _window, cx)
        });
        let industrial_mc_simulator_bind_input = cx.new(|cx| {
            InputState::new(_window, cx)
                .default_value(simulator_setting(
                    IndustrialMode::MitsubishiMc,
                    "bind",
                    "127.0.0.1:0",
                ))
                .placeholder("127.0.0.1:0")
        });
        let industrial_mc_simulator_memory_input = cx.new(|cx| {
            InputState::new(_window, cx)
                .default_value(simulator_setting(
                    IndustrialMode::MitsubishiMc,
                    "memory_points",
                    "65536",
                ))
                .placeholder("65536")
        });
        let industrial_mc_simulator_connections_input = cx.new(|cx| {
            InputState::new(_window, cx)
                .default_value(simulator_setting(
                    IndustrialMode::MitsubishiMc,
                    "max_connections",
                    "8",
                ))
                .placeholder("8")
        });

        let monitor = cx.new(|cx| {
            super::super::opcua_monitor::OpcUaMonitorView::new(
                persisted_session.workspace.opcua_monitor_groups.clone(),
                _window,
                cx,
            )
        });
        cx.subscribe(
            &monitor,
            |this, _, event: &super::super::opcua_monitor::MonitorEvent, cx| match event {
                super::super::opcua_monitor::MonitorEvent::Delete(action) => this.confirm_monitor_delete(action.clone(), cx),
                super::super::opcua_monitor::MonitorEvent::Paste => this.paste_monitor_nodes(cx),
                super::super::opcua_monitor::MonitorEvent::Import => this.prompt_import_monitor_groups(cx),
                super::super::opcua_monitor::MonitorEvent::ExportValues => this.export_acquired_values(true, cx),
                super::super::opcua_monitor::MonitorEvent::BatchWrite => this.open_batch_write(true, cx),
                super::super::opcua_monitor::MonitorEvent::Export(format) => this.export_monitor_group(*format, cx),
                super::super::opcua_monitor::MonitorEvent::Save => this.save_gui_session_now(cx),
                super::super::opcua_monitor::MonitorEvent::Recovery(enabled) => {
                    if let Err(error) = this.industrial.runtime.send(crate::gui::industrial::IndustrialCommand::ConfigureMonitorRecovery(*enabled)) {
                        this.industrial.monitor.update(cx, |view, cx| view.failure(&error, cx));
                    }
                }
                super::super::opcua_monitor::MonitorEvent::Execute(request) => {
                    this.industrial.operation_pending = true;
                    if let Err(error) = this.industrial.runtime.send(
                        crate::gui::industrial::IndustrialCommand::InspectOpcUa {
                            request: request.clone(),
                        },
                    ) {
                        this.industrial.operation_pending = false;
                        this.industrial
                            .monitor
                            .update(cx, |view, cx| view.failure(&error, cx));
                        this.set_local_error_message(error, cx);
                    }
                    cx.notify();
                }
            },
        )
        .detach();
        let points = cx.new(|cx| {
            super::super::point_lists::PointListsView::new(
                persisted_session.workspace.industrial_point_lists.clone(),
                _window,
                cx,
            )
        });
        cx.subscribe(
            &points,
            |this, _, event: &super::super::point_lists::PointListEvent, cx| match event {
                super::super::point_lists::PointListEvent::Navigate(action) => this.request_point_navigation(action.clone(), cx),
                super::super::point_lists::PointListEvent::Delete(action) => this.confirm_client_point_delete(action.clone(), cx),
                super::super::point_lists::PointListEvent::Import => this.prompt_import_client_points(cx),
                super::super::point_lists::PointListEvent::Paste => this.paste_client_points(cx),
                super::super::point_lists::PointListEvent::ExportValues => this.export_acquired_values(false, cx),
                super::super::point_lists::PointListEvent::BatchWrite => this.open_batch_write(false, cx),
                super::super::point_lists::PointListEvent::Export(format) => this.export_client_points(*format, cx),
                super::super::point_lists::PointListEvent::Save => this.save_gui_session_now(cx),
                super::super::point_lists::PointListEvent::Command(command) => {
                    let write_run = match command.as_ref() {
                        crate::gui::industrial::IndustrialCommand::WritePoint { run_id, .. } => Some(run_id),
                        _ => None,
                    };
                    let was_pending = this.industrial.operation_pending;
                    if write_run.is_some() {
                        this.industrial.operation_pending = true;
                    }
                    if let Err(error) = this.industrial.runtime.send(command.as_ref().clone()) {
                        if let Some(run_id) = write_run {
                            let message = format!("Write not queued; no write was sent: {error}");
                            this.industrial.points.update(cx, |view, cx| {
                                view.write_result(run_id, &message, cx);
                            });
                            this.industrial.operation_pending = was_pending;
                        } else {
                            this.industrial.points.update(cx, |view, cx| view.failure(&error, cx));
                        }
                        this.set_local_error_message(error, cx);
                    }
                    cx.notify();
                }
            },
        )
        .detach();
        let iec104_simulator_bind = cx.new(|cx| {
            InputState::new(_window, cx).default_value(simulator_setting(
                IndustrialMode::Iec104,
                "bind",
                "127.0.0.1:0",
            ))
        });
        let iec104_station_inputs = [
            (
                "quality",
                simulator_setting(IndustrialMode::Iec104, "quality", "0"),
            ),
        ]
        .into_iter()
        .map(|(key, value)| {
            (
                key,
                cx.new(|cx| InputState::new(_window, cx).default_value(value)),
            )
        })
        .collect();
        let (snmp_runtime, snmp_events) = crate::gui::industrial::snmp::spawn();
        let snmp = cx.new(|cx| super::super::snmp_workspace::SnmpWorkspaceView::new(
            persisted_session.workspace.snmp_workspace.clone(), snmp_runtime.clone(), snmp_events, _window, cx));
        cx.subscribe(&snmp, |this, _, _: &super::super::snmp_workspace::Save, cx| this.save_gui_session_now(cx)).detach();
        let (snmp_service_runtime, snmp_service_events) = crate::gui::industrial::snmp_service::spawn();
        let snmp_service = cx.new(|cx| super::super::snmp_service::SnmpServiceView::new(
            persisted_session.workspace.snmp_agent.clone(), snmp_service_runtime.clone(), snmp_service_events, _window, cx));
        cx.subscribe(&snmp_service, |this, _, _: &super::super::snmp_service::Save, cx| this.save_gui_session_now(cx)).detach();
        let (snmp_sender_runtime, snmp_sender_events) = crate::gui::industrial::snmp_sender::spawn();
        let snmp_sender = cx.new(|cx| super::super::snmp_sender::SnmpSenderView::new(
            persisted_session.workspace.snmp_sender.clone(), snmp_sender_runtime.clone(), snmp_sender_events, _window, cx));
        cx.subscribe(&snmp_sender, |this, _, _: &super::super::snmp_sender::Save, cx| this.save_gui_session_now(cx)).detach();
        let (snmp_receiver_runtime, snmp_receiver_events) = crate::gui::industrial::snmp_receiver::spawn();
        let snmp_receiver = cx.new(|cx| super::super::snmp_receiver::SnmpReceiverView::new(
            persisted_session.workspace.snmp_receiver.clone(), snmp_receiver_runtime.clone(), snmp_receiver_events, _window, cx));
        cx.subscribe(&snmp_receiver, |this, _, event: &super::super::snmp_receiver::ViewEvent, cx| match event {
            super::super::snmp_receiver::ViewEvent::Save => this.save_gui_session_now(cx),
            super::super::snmp_receiver::ViewEvent::Inspect(json) => this.open_status_details(json.clone(), cx),
        }).detach();
        let (dlt645_runtime, dlt645_events) = crate::gui::industrial::dlt645::spawn();
        let dlt645 = cx.new(|cx| super::super::dlt645_workspace::Dlt645WorkspaceView::new(
            persisted_session.workspace.dlt645_workspace.clone(), dlt645_runtime.clone(), dlt645_events, _window, cx));
        cx.subscribe(&dlt645, |this, _, _: &super::super::dlt645_workspace::Save, cx| this.save_gui_session_now(cx)).detach();
        let service_draft = serde_json::from_str(&simulator_setting(IndustrialMode::Dlt645, "connection", "")).unwrap_or_else(|_| super::dlt645::default_service_connection());
        let dlt645_service_connection = super::super::dlt645_workspace::connection::ConnectionFields::new(&service_draft, _window, cx);
        let dlt645_service_inputs = ["response_delay_ms"].into_iter().map(|key| {
            (key, cx.new(|cx| InputState::new(_window, cx).default_value(simulator_setting(IndustrialMode::Dlt645, key, "0"))))
        }).collect();
        let iec104 = cx.new(|cx| {
            super::super::iec104_workspace::Iec104WorkspaceView::new(
                persisted_session.workspace.iec104_workspace.clone(),
                _window,
                cx,
            )
        });
        cx.subscribe(
            &iec104,
            |this, _, event: &super::super::iec104_workspace::Iec104WorkspaceEvent, cx| match event
            {
                super::super::iec104_workspace::Iec104WorkspaceEvent::Save => {
                    this.save_gui_session_now(cx)
                }
                super::super::iec104_workspace::Iec104WorkspaceEvent::Command(command) => {
                    if let Err(error) = this.industrial.runtime.send(command.as_ref().clone()) {
                        this.industrial
                            .iec104
                            .update(cx, |view, cx| view.failure(&error, cx));
                    }
                }
            },
        )
        .detach();
        let bacnet = cx.new(|cx| {
            super::super::bacnet_workspace::BacnetWorkspaceView::new(
                persisted_session.workspace.bacnet_workspace.clone(),
                _window,
                cx,
            )
        });
        cx.subscribe_in(
            &bacnet,
            _window,
            |this, _, event: &super::super::bacnet_workspace::BacnetWorkspaceEvent, window, cx| {
                match event {
                    super::super::bacnet_workspace::BacnetWorkspaceEvent::Save => {
                        this.save_gui_session_now(cx)
                    }
                    super::super::bacnet_workspace::BacnetWorkspaceEvent::UseDevice {
                        host,
                        port,
                    } => {
                        this.industrial
                            .bacnet_host_input
                            .update(cx, |input, cx| input.set_value(host.clone(), window, cx));
                        this.industrial.bacnet_port_input.update(cx, |input, cx| {
                            input.set_value(port.to_string(), window, cx)
                        });
                        if this.industrial.connected {
                            if let Err(error) = this
                                .industrial
                                .runtime
                                .send(crate::gui::industrial::IndustrialCommand::Disconnect)
                            {
                                this.set_local_error_message(error, cx);
                                return;
                            }
                        }
                        this.set_local_toast_message(
                            "Device selected; connect to browse this endpoint",
                            cx,
                        );
                    }
                    super::super::bacnet_workspace::BacnetWorkspaceEvent::Execute {
                        run_id,
                        command,
                    } => {
                        if let Err(error) = this.industrial.runtime.send(
                            crate::gui::industrial::IndustrialCommand::BacnetWorkspace {
                                run_id: run_id.clone(),
                                command: command.clone(),
                            },
                        ) {
                            this.industrial
                                .bacnet
                                .update(cx, |view, cx| view.failure(&error, cx));
                        }
                    }
                }
            },
        )
        .detach();
        let mut state = Self {
            value_baseline: None,
            batch_write: None,
            dlt645, dlt645_runtime, dlt645_service_connection, dlt645_service_inputs, snmp, snmp_runtime,
            snmp_service, snmp_service_runtime,
            snmp_receiver, snmp_receiver_runtime, snmp_service_tab: 0,
            snmp_sender, snmp_sender_runtime,
            iec104,
            iec104_simulator_bind,
            iec104_station_inputs,
            iec104_station_controls: simulator_setting(
                IndustrialMode::Iec104,
                "allow_controls",
                "false",
            ) == "true",
            bacnet,
            bacnet_visible: true,
            points,
            points_visible: true,
            monitor,
            monitor_visible: true,
            monitor_log_expanded: [false; 2],
            _subscriptions: Vec::new(),
            runtime: industrial_runtime,
            mode: IndustrialMode::from_index(persisted_session.workspace.industrial_mode),
            operation_mode: IndustrialOperationMode::Read,
            backend_ready: false,
            connected: false,
            connected_protocol: None,
            operation_pending: false,
            service_pending: false,
            simulator: None,
            host_input: industrial_host_input,
            port_input: industrial_port_input,
            unit_id_input: industrial_unit_id_input,
            timeout_input: industrial_timeout_input,
            client_timeouts,
            area_select: industrial_area_select,
            address_input: industrial_address_input,
            quantity_input: industrial_quantity_input,
            values_input: industrial_values_input,
            simulator_bind_input: industrial_simulator_bind_input,
            simulator_memory_input: industrial_simulator_memory_input,
            simulator_delay_input: industrial_simulator_delay_input,
            simulator_reject_input: industrial_simulator_reject_input,
            opcua_security: persisted_session.workspace.opcua_security.clone(),
            modbus_serial: ModbusTransportFields::new(
                &persisted_session.workspace.modbus_serial,
                _window,
                cx,
            ),
            modbus_server_serial: ModbusTransportFields::new(
                &active_industrial_profile(
                    industrial_profiles,
                    active_industrial_profiles,
                    IndustrialMode::Modbus,
                )
                .settings,
                _window,
                cx,
            ),
            opcua_host_input: industrial_opcua_host_input,
            opcua_port_input: industrial_opcua_port_input,
            opcua_path_input: industrial_opcua_path_input,
            opcua_username_input: industrial_opcua_username_input,
            opcua_password_input: industrial_opcua_password_input,
            opcua_node_input: industrial_opcua_node_input,
            opcua_data_type_select: industrial_opcua_data_type_select,
            opcua_value_input: industrial_opcua_value_input,
            opcua_simulator_bind_input: industrial_opcua_simulator_bind_input,
            opcua_simulator_path_input: industrial_opcua_simulator_path_input,
            ethernet_ip_host_input: industrial_ethernet_ip_host_input,
            ethernet_ip_port_input: industrial_ethernet_ip_port_input,
            ethernet_ip_tag_input: industrial_ethernet_ip_tag_input,
            ethernet_ip_data_type_select: industrial_ethernet_ip_data_type_select,
            ethernet_ip_value_input: industrial_ethernet_ip_value_input,
            ethernet_ip_simulator_bind_input: industrial_ethernet_ip_simulator_bind_input,
            bacnet_host_input: industrial_bacnet_host_input,
            bacnet_port_input: industrial_bacnet_port_input,
            bacnet_object_type_select: industrial_bacnet_object_type_select,
            bacnet_instance_input: industrial_bacnet_instance_input,
            bacnet_property_select: industrial_bacnet_property_select,
            bacnet_data_type_select: industrial_bacnet_data_type_select,
            bacnet_value_input: industrial_bacnet_value_input,
            bacnet_priority_input: industrial_bacnet_priority_input,
            bacnet_simulator_bind_input: industrial_bacnet_simulator_bind_input,
            bacnet_simulator_device_input: industrial_bacnet_simulator_device_input,
            s7_host_input: industrial_s7_host_input,
            s7_port_input: industrial_s7_port_input,
            s7_rack_input: industrial_s7_rack_input,
            s7_slot_input: industrial_s7_slot_input,
            s7_connection_type_select: industrial_s7_connection_type_select,
            s7_area_select: industrial_s7_area_select,
            s7_db_input: industrial_s7_db_input,
            s7_offset_input: industrial_s7_offset_input,
            s7_bit_input: industrial_s7_bit_input,
            s7_data_type_select: industrial_s7_data_type_select,
            s7_quantity_input: industrial_s7_quantity_input,
            s7_value_input: industrial_s7_value_input,
            s7_simulator_bind_input: industrial_s7_simulator_bind_input,
            s7_simulator_memory_input: industrial_s7_simulator_memory_input,
            s7_simulator_connections_input: industrial_s7_simulator_connections_input,
            fins_host_input: industrial_fins_host_input,
            fins_port_input: industrial_fins_port_input,
            fins_source_node_input: industrial_fins_source_node_input,
            fins_destination_node_input: industrial_fins_destination_node_input,
            fins_unit_input: industrial_fins_unit_input,
            fins_word_order_select: industrial_fins_word_order_select,
            fins_area_select: industrial_fins_area_select,
            fins_bank_input: industrial_fins_bank_input,
            fins_address_input: industrial_fins_address_input,
            fins_bit_input: industrial_fins_bit_input,
            fins_data_type_select: industrial_fins_data_type_select,
            fins_quantity_input: industrial_fins_quantity_input,
            fins_value_input: industrial_fins_value_input,
            fins_simulator_bind_input: industrial_fins_simulator_bind_input,
            fins_simulator_memory_input: industrial_fins_simulator_memory_input,
            fins_simulator_connections_input: industrial_fins_simulator_connections_input,
            fins_simulator_node_input: industrial_fins_simulator_node_input,
            fins_simulator_word_order_select: industrial_fins_simulator_word_order_select,
            mc_host_input: industrial_mc_host_input,
            mc_port_input: industrial_mc_port_input,
            mc_profile_select: industrial_mc_profile_select,
            mc_network_input: industrial_mc_network_input,
            mc_station_input: industrial_mc_station_input,
            mc_module_io_input: industrial_mc_module_io_input,
            mc_multidrop_input: industrial_mc_multidrop_input,
            mc_address_input: industrial_mc_address_input,
            mc_data_type_select: industrial_mc_data_type_select,
            mc_quantity_input: industrial_mc_quantity_input,
            mc_value_input: industrial_mc_value_input,
            mc_simulator_bind_input: industrial_mc_simulator_bind_input,
            mc_simulator_memory_input: industrial_mc_simulator_memory_input,
            mc_simulator_connections_input: industrial_mc_simulator_connections_input,
            logs: Default::default(),
            log_scroll: Default::default(),
            last_result: None,
            status_errors: Default::default(),
        };
        state._subscriptions = state.bind_configuration_inputs(cx);
        state
    }
}
