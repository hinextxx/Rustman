use super::*;

impl RustmanAppView {
    pub(in crate::gui::views::app_view) fn set_industrial_mode(&mut self, mode: IndustrialMode, cx: &mut Context<Self>) {
        if self.industrial.mode != mode {
            self.request_point_navigation(super::point_lists::PointNavigation::Protocol(mode), cx);
        }
    }

    pub(in crate::gui::views::app_view) fn set_industrial_mode_now(&mut self, mode: IndustrialMode, cx: &mut Context<Self>) {
        self.industrial
            .bacnet
            .update(cx, |view, cx| view.pause_polling(cx));
        self.industrial.points.update(cx, |view, cx| view.stop(cx));
        self.industrial.snmp.update(cx, |view, cx| view.pause_polling(cx));
        self.industrial.mode = mode;
        self.industrial.last_result = None;
        cx.notify();
    }


    pub(in crate::gui::views::app_view) fn toggle_industrial_local_service(
        &mut self,
        mode: IndustrialMode,
        cx: &mut Context<Self>,
    ) {
        match mode {
            IndustrialMode::Snmp => self.set_local_error_message("SNMP agent service is not available", cx),
            IndustrialMode::Modbus => self.toggle_industrial_simulator(cx),
            IndustrialMode::OpcUa => self.toggle_opcua_simulator(cx),
            IndustrialMode::EthernetIp => self.toggle_ethernet_ip_simulator(cx),
            IndustrialMode::Iec104 => self.toggle_iec104_simulator(cx),
            IndustrialMode::Dlt645 => self.toggle_dlt645_simulator(cx),
            IndustrialMode::Bacnet => self.toggle_bacnet_simulator(cx),
            IndustrialMode::SiemensS7 => self.toggle_siemens_s7_simulator(cx),
            IndustrialMode::OmronFins => self.toggle_omron_fins_simulator(cx),
            IndustrialMode::MitsubishiMc => self.toggle_mitsubishi_mc_simulator(cx),
        }
    }

    pub(in crate::gui::views::app_view) fn set_industrial_operation_mode(
        &mut self,
        mode: IndustrialOperationMode,
        cx: &mut Context<Self>,
    ) {
        self.industrial.operation_mode = mode;
        cx.notify();
    }
}
