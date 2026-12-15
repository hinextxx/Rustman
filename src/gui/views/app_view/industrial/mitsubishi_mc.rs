use super::*;

impl RustmanAppView {
    pub(super) fn render_industrial_mitsubishi_mc(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        v_flex()
            .flex_1()
            .min_h_0()
            .gap(WORKSPACE_GAP)
            .child(self.render_mitsubishi_mc_connection_panel(window, cx))
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .items_start()
                    .gap(WORKSPACE_GAP)
                    .child(self.render_point_workspace(self.render_mitsubishi_mc_operation_panel(window, cx).into_any_element(), window, cx)),
            )
            .child(self.render_industrial_log_panel(IndustrialOwner::Client, window, cx))
    }

    fn render_mitsubishi_mc_connection_panel(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_busy = self.industrial.operation_pending;
        let connected = self.industrial.connected_protocol == Some(ProtocolId::MitsubishiMc);
        let another_connected = self.industrial.connected && !connected;
        v_flex().w_full().min_w_0().flex_shrink_0().p(PANEL_PADDING)
            .border_1().border_color(cx.theme().border).rounded(cx.theme().radius)
            .bg(cx.theme().secondary)
            .child(ui_layout::connection_row()
                    .child(connection_field("PLC host", ConnectionWidth::text("192.168.100.100", 260.).accessory(),
                        Input::new(&self.industrial.mc_host_input).with_size(FORM_CONTROL_SIZE).w_full().cleanable(true).disabled(connected), window, cx))
                    .child(connection_field("Port", ConnectionWidth::text("65535", 88.),
                        Input::new(&self.industrial.mc_port_input).with_size(FORM_CONTROL_SIZE).w_full().disabled(connected), window, cx))
                    .child(connection_field("PLC profile and frame", ConnectionWidth::text("QnU built-in · Binary 3E", 260.).accessory(),
                        // Keep long model names readable without widening the toolbar field.
                        Select::new(&self.industrial.mc_profile_select).with_size(FORM_CONTROL_SIZE).w_full().menu_width(px(320.)).disabled(connected), window, cx))
                    .child(connection_field("Network", ConnectionWidth::text("255", 76.),
                        Input::new(&self.industrial.mc_network_input).with_size(FORM_CONTROL_SIZE).w_full().disabled(connected), window, cx))
                    .child(connection_field("Station", ConnectionWidth::text("255", 72.),
                        Input::new(&self.industrial.mc_station_input).with_size(FORM_CONTROL_SIZE).w_full().disabled(connected), window, cx))
                    .child(connection_field("Module I/O", ConnectionWidth::text("0x03FF", 96.),
                        Input::new(&self.industrial.mc_module_io_input).with_size(FORM_CONTROL_SIZE).w_full().disabled(connected), window, cx))
                    .child(connection_field("Multidrop", ConnectionWidth::text("255", 80.),
                        Input::new(&self.industrial.mc_multidrop_input).with_size(FORM_CONTROL_SIZE).w_full().disabled(connected), window, cx))
                    .child(connection_field("Timeout ms", ConnectionWidth::text("30000", 100.),
                        Input::new(self.industrial.client_timeout(IndustrialMode::MitsubishiMc)).with_size(FORM_CONTROL_SIZE).w_full().disabled(connected), window, cx))

                    .child(connection_action(gpui_kit::ElementId::Name(format!("mitsubishi-mc-connect-{connected}-{is_busy}").into()), window, cx)
                        .with_variant(if connected { ButtonVariant::Secondary } else { ButtonVariant::Primary })
                        .label(if is_busy { tr("Working...") } else if connected { tr("Disconnect") } else { tr("Connect") })
                        .tooltip("The PLC profile controls device validation and Binary 3E/4E framing.")
                        .disabled(is_busy || another_connected)
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_mitsubishi_mc_connection(cx)))))
    }

    fn render_mitsubishi_mc_operation_panel(
        &self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let write_mode = self.industrial.operation_mode == IndustrialOperationMode::Write;
        let connected = self.industrial.connected_protocol == Some(ProtocolId::MitsubishiMc);
        let last_result = self.industrial.last_result.clone();
        v_flex()
            .flex_1()
            .h_full()
            .min_w(px(520.))
            .min_h_0()
            .border_1()
            .border_color(cx.theme().border)
            .rounded(cx.theme().radius)
            .overflow_hidden()
            .child(
                self.workspace_tabs("mitsubishi-mc-operation-tabs", self.industrial.operation_mode as usize)
                    .on_click(cx.listener(|this, index: &usize, _, cx| {
                        this.set_industrial_operation_mode(
                            IndustrialOperationMode::from_index(*index),
                            cx,
                        );
                    }))
                    .child(Tab::new().label(tr("Read")))
                    .child(Tab::new().label(tr("Write"))),
            )
            .child(fill_scroll_viewport(
                "render_mitsubishi_mc_operation_panel-body",
                v_flex()
                    .min_h_full()
                    .flex_shrink_0()
                    .child(
                        v_flex().flex_shrink_0().p(PANEL_PADDING).gap(WORKSPACE_GAP).child(
                            h_flex()
                                .w_full()
                                .min_w_0()
                                .gap(WORKSPACE_GAP)
                                .items_end()
                                .child(
                                    v_flex()
                                        .flex_1()
                                        .min_w(px(190.))
                                        .gap_1()
                                        .child(self.render_box_title(cx, "Device address"))
                                        .child(
                                            Input::new(&self.industrial.mc_address_input)
                                                .cleanable(true)
                                                .w_full(),
                                        ),
                                )
                                .child(
                                    v_flex()
                                        .w(px(130.))
                                        .gap_1()
                                        .child(self.render_box_title(cx, "Data type"))
                                        .child(
                                            Select::new(&self.industrial.mc_data_type_select)
                                                .w_full(),
                                        ),
                                )
                                .child(if write_mode {
                                    v_flex()
                                        .flex_1()
                                        .min_w(px(160.))
                                        .gap_1()
                                        .child(self.render_box_title(cx, "Value"))
                                        .child(
                                            Input::new(&self.industrial.mc_value_input)
                                                .cleanable(true)
                                                .w_full(),
                                        )
                                        .into_any_element()
                                } else {
                                    v_flex()
                                        .w(px(110.))
                                        .gap_1()
                                        .child(self.render_box_title(cx, "Quantity"))
                                        .child(Input::new(&self.industrial.mc_quantity_input))
                                        .into_any_element()
                                })
                                .child(
                                    Button::new(gpui_kit::ElementId::Name(
                                        format!(
                                            "mitsubishi-mc-execute-{}-{}",
                                            self.industrial.operation_mode as usize,
                                            self.industrial.operation_pending
                                        )
                                        .into(),
                                    ))
                                    .with_size(FORM_CONTROL_SIZE)
                                    .with_variant(ButtonVariant::Primary)
                                    .icon(Icon::new(IconName::ArrowRight).size(px(13.)))
                                    .label(if self.industrial.operation_pending {
                                        "Running..."
                                    } else if write_mode {
                                        tr("Write")
                                    } else {
                                        tr("Read")
                                    })
                                    .disabled(!connected || self.industrial.operation_pending)
                                    .on_click(cx.listener(
                                        |this, _, _, cx| {
                                            this.execute_mitsubishi_mc_operation(cx);
                                        },
                                    )),
                                ),
                        ),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_h(px(180.))
                            .border_t_1()
                            .border_color(cx.theme().border)
                            .child(self.render_industrial_result_header(cx))
                            .child(if let Some(last_result) = last_result {
                                div()
                                    .flex_1()
                                    .min_h_0()
                                    .p(PANEL_PADDING)
                                    .child(
                                        TextView::markdown(
                                            "mitsubishi-mc-latest-value",
                                            format!("```json\n{}\n```", last_result.value))
                                        .scrollable(true)
                                        .selectable(true),
                                    )
                                    .into_any_element()
                            } else {
                                self.render_empty_state(
                                    cx,
                                    "No Mitsubishi MC value yet",
                                    "Connect and read or write a PLC device address.",
                                )
                                .into_any_element()
                            }),
                    ),
            ))
    }

    }
