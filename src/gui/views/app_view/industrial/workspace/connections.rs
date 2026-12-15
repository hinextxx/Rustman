//! Capture only connection definitions; credentials and runtime intent are session-only.
use super::*;
use crate::gui::session::industrial_connections::*;
use gpui_kit::App;

impl IndustrialState {
    pub(in crate::gui::views::app_view) fn client_timeout(
        &self,
        mode: IndustrialMode,
    ) -> &Entity<InputState> {
        self.client_timeouts
            .get(&mode)
            .unwrap_or(&self.timeout_input)
    }

    pub(in crate::gui::views::app_view) fn connection_drafts(
        &self,
        cx: &App,
    ) -> IndustrialConnectionsDraft {
        let text = |input: &Entity<InputState>| input.read(cx).value().to_string();
        IndustrialConnectionsDraft {
            opcua: OpcUaConnectionDraft {
                host: text(&self.opcua_host_input),
                port: text(&self.opcua_port_input),
                path: text(&self.opcua_path_input),
                timeout_ms: text(self.client_timeout(IndustrialMode::OpcUa)),
            },
            ethernet_ip: EthernetIpConnectionDraft {
                host: text(&self.ethernet_ip_host_input),
                port: text(&self.ethernet_ip_port_input),
                timeout_ms: text(self.client_timeout(IndustrialMode::EthernetIp)),
            },
            bacnet: BacnetConnectionDraft {
                host: text(&self.bacnet_host_input),
                port: text(&self.bacnet_port_input),
                timeout_ms: text(self.client_timeout(IndustrialMode::Bacnet)),
            },
            s7: S7ConnectionDraft {
                host: text(&self.s7_host_input),
                port: text(&self.s7_port_input),
                rack: text(&self.s7_rack_input),
                slot: text(&self.s7_slot_input),
                connection_type: self
                    .s7_connection_type_select
                    .read(cx)
                    .selected_value()
                    .copied()
                    .unwrap_or_default()
                    .to_string(),
                timeout_ms: text(self.client_timeout(IndustrialMode::SiemensS7)),
            },
            fins: FinsConnectionDraft {
                host: text(&self.fins_host_input),
                port: text(&self.fins_port_input),
                source_node: text(&self.fins_source_node_input),
                destination_node: text(&self.fins_destination_node_input),
                unit: text(&self.fins_unit_input),
                word_order: self
                    .fins_word_order_select
                    .read(cx)
                    .selected_value()
                    .copied()
                    .unwrap_or_default()
                    .to_string(),
                timeout_ms: text(self.client_timeout(IndustrialMode::OmronFins)),
            },
            mc: McConnectionDraft {
                host: text(&self.mc_host_input),
                port: text(&self.mc_port_input),
                profile: self
                    .mc_profile_select
                    .read(cx)
                    .selected_value()
                    .copied()
                    .unwrap_or_default()
                    .to_string(),
                network: text(&self.mc_network_input),
                station: text(&self.mc_station_input),
                module_io: text(&self.mc_module_io_input),
                multidrop: text(&self.mc_multidrop_input),
                timeout_ms: text(self.client_timeout(IndustrialMode::MitsubishiMc)),
            },
        }
    }
}
