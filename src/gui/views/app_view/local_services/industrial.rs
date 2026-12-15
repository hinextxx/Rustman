use super::*;

impl RustmanAppView {
    pub(super) fn render_industrial_local_services(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mode = self.local_services.active_industrial_kind;

        v_flex()
            .flex_1()
            .h_full()
            .min_w_0()
            .min_h_0()
            .gap(WORKSPACE_GAP)
            .child(
                div()
                    .w_full()
                    .h(TAB_HEIGHT)
                    .flex_none()
                    .min_w_0()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().tab_bar)
                    .child(
                        self.workspace_tabs("local-services-industrial-protocol-tabs", mode as usize)
                            .on_click(cx.listener(|this, index: &usize, window, cx| {
                                this.set_local_industrial_mode(
                                    IndustrialMode::from_index(*index),
                                    window,
                                    cx,
                                );
                            }))
                            .child(Tab::new().label("Modbus"))
                            .child(Tab::new().label("OPC UA"))
                            .child(Tab::new().label("EtherNet/IP"))
                            .child(Tab::new().label("BACnet"))
                            .child(Tab::new().label("Siemens S7"))
                            .child(Tab::new().label("Omron FINS"))
                            .child(Tab::new().label("Mitsubishi MC"))
                            .child(Tab::new().label("IEC 104"))
                            .child(Tab::new().label("DL/T 645"))
                            .child(Tab::new().label("SNMP")),
                    ),
            )
            .when(mode == IndustrialMode::Snmp, |layout| layout
                .child(div().w_full().h(TAB_HEIGHT).flex_none().min_w_0()
                    .child(self.workspace_tabs("snmp-service-capabilities", self.industrial.snmp_service_tab)
                        .on_click(cx.listener(|this,index:&usize,_,cx| {
                            if this.ensure_point_cells_finished(cx) {this.industrial.snmp_service_tab=(*index).min(2);cx.notify();}
                        }))
                        .child(Tab::new().label(tr("Read-only agent")))
                        .child(Tab::new().label(tr("Notification receiver")))
                        .child(Tab::new().label(tr("Notification sender")))))
                .when(self.industrial.snmp_service_tab == 0, |layout| layout.child(self.industrial.snmp_service.clone()))
                .when(self.industrial.snmp_service_tab == 1, |layout| layout.child(self.industrial.snmp_receiver.clone()))
                .when(self.industrial.snmp_service_tab == 2, |layout| layout.child(self.industrial.snmp_sender.clone())))
            .when(mode != IndustrialMode::Snmp, |layout| layout
            .child(self.render_industrial_profile_toolbar(mode, cx))
            .child(
                v_flex()
                    .flex_1()
                    .h_full()
                    .w_full()
                    .min_w_0()
                    .min_h_0()
                    .gap(WORKSPACE_GAP)
                    .child(
                        div()
                            .flex_1()
                            .w_full()
                            .min_w_0()
                            .min_h_0()
                            .child(self.render_industrial_local_service_panel(mode, window, cx)),
                    )
                    .child(self.render_industrial_log_panel(IndustrialOwner::Service, window, cx)),
            ))
    }
}
