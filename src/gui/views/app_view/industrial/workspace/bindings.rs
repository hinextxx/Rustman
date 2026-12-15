use super::IndustrialState;
use crate::gui::views::app_view::RustmanAppView;
use gpui_kit::{Context, Subscription};

impl IndustrialState {
    pub(super) fn bind_configuration_inputs(
        &self,
        cx: &mut Context<RustmanAppView>,
    ) -> Vec<Subscription> {
        let mut subscriptions = Vec::new();
        let configuration_inputs = [
            self.opcua_host_input.clone(),
            self.opcua_port_input.clone(),
            self.opcua_path_input.clone(),
            self.ethernet_ip_host_input.clone(),
            self.ethernet_ip_port_input.clone(),
            self.bacnet_host_input.clone(),
            self.bacnet_port_input.clone(),
            self.s7_host_input.clone(),
            self.s7_port_input.clone(),
            self.s7_rack_input.clone(),
            self.s7_slot_input.clone(),
            self.fins_host_input.clone(),
            self.fins_port_input.clone(),
            self.fins_source_node_input.clone(),
            self.fins_destination_node_input.clone(),
            self.fins_unit_input.clone(),
            self.mc_host_input.clone(),
            self.mc_port_input.clone(),
            self.mc_network_input.clone(),
            self.mc_station_input.clone(),
            self.mc_module_io_input.clone(),
            self.mc_multidrop_input.clone(),
            self.host_input.clone(),
            self.port_input.clone(),
            self.unit_id_input.clone(),
            self.timeout_input.clone(),
            self.simulator_bind_input.clone(),
            self.simulator_memory_input.clone(),
            self.simulator_delay_input.clone(),
            self.simulator_reject_input.clone(),
            self.opcua_simulator_bind_input.clone(),
            self.opcua_simulator_path_input.clone(),
            self.ethernet_ip_simulator_bind_input.clone(),
            self.bacnet_simulator_bind_input.clone(),
            self.bacnet_simulator_device_input.clone(),
            self.s7_simulator_bind_input.clone(),
            self.s7_simulator_memory_input.clone(),
            self.s7_simulator_connections_input.clone(),
            self.fins_simulator_bind_input.clone(),
            self.fins_simulator_memory_input.clone(),
            self.fins_simulator_connections_input.clone(),
            self.fins_simulator_node_input.clone(),
            self.mc_simulator_bind_input.clone(),
            self.mc_simulator_memory_input.clone(),
            self.mc_simulator_connections_input.clone(),
        ];
        for input in configuration_inputs
            .into_iter()
            .chain(self.client_timeouts.values().cloned())
        {
            subscriptions.push(cx.subscribe(
                &input,
                |view, _, _: &gpui_kit::component::input::InputEvent, cx| {
                    view.schedule_gui_session_save(cx);
                },
            ));
        }

        for select in [
            self.s7_connection_type_select.clone(),
            self.fins_word_order_select.clone(),
            self.fins_simulator_word_order_select.clone(),
            self.mc_profile_select.clone(),
        ] {
            subscriptions.push(cx.subscribe(
                &select,
                |view,
                 _,
                 _: &gpui_kit::component::select::SelectEvent<
                    gpui_kit::component::select::SearchableVec<&'static str>,
                >,
                 cx| view.schedule_gui_session_save(cx),
            ));
        }
        subscriptions
    }
}
