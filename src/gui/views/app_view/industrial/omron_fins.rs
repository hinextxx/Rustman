use super::*;

impl RustmanAppView {
    pub(super) fn render_industrial_omron_fins(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        v_flex()
            .flex_1()
            .min_h_0()
            .gap(WORKSPACE_GAP)
            .child(self.render_omron_fins_connection_panel(window, cx))
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .items_start()
                    .gap(WORKSPACE_GAP)
                    .child(self.render_point_workspace(self.render_omron_fins_operation_panel(window, cx).into_any_element(), window, cx)),
            )
            .child(self.render_industrial_log_panel(IndustrialOwner::Client, window, cx))
    }

    fn render_omron_fins_connection_panel(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_busy = self.industrial.operation_pending;
        let connected = self.industrial.connected_protocol == Some(ProtocolId::OmronFins);
        let another_connected = self.industrial.connected && !connected;
        v_flex().w_full().min_w_0().flex_shrink_0().p(PANEL_PADDING)
            .border_1().border_color(cx.theme().border).rounded(cx.theme().radius)
            .bg(cx.theme().secondary)
            .child(ui_layout::connection_row()
                    .child(connection_field("PLC host", ConnectionWidth::text("192.168.100.100", 260.).accessory(),
                        Input::new(&self.industrial.fins_host_input).with_size(FORM_CONTROL_SIZE).w_full().cleanable(true).disabled(connected), window, cx))
                    .child(connection_field("Port", ConnectionWidth::text("65535", 88.),
                        Input::new(&self.industrial.fins_port_input).with_size(FORM_CONTROL_SIZE).w_full().disabled(connected), window, cx))
                    .child(connection_field("Source node", ConnectionWidth::text("255", 90.),
                        Input::new(&self.industrial.fins_source_node_input).with_size(FORM_CONTROL_SIZE).w_full().disabled(connected), window, cx))
                    .child(connection_field("PLC node", ConnectionWidth::text("255", 80.),
                        Input::new(&self.industrial.fins_destination_node_input).with_size(FORM_CONTROL_SIZE).w_full().disabled(connected), window, cx))
                    .child(connection_field("Unit", ConnectionWidth::text("255", 64.),
                        Input::new(&self.industrial.fins_unit_input).with_size(FORM_CONTROL_SIZE).w_full().disabled(connected), window, cx))
                    .child(connection_field("Word order", ConnectionWidth::text("CDAB", 110.).accessory(),
                        Select::new(&self.industrial.fins_word_order_select).with_size(FORM_CONTROL_SIZE).w_full().disabled(connected), window, cx))
                    .child(connection_field("Timeout ms", ConnectionWidth::text("30000", 100.),
                        Input::new(self.industrial.client_timeout(IndustrialMode::OmronFins)).with_size(FORM_CONTROL_SIZE).w_full().disabled(connected), window, cx))

                    .child(connection_action(gpui_kit::ElementId::Name(format!("omron-fins-connect-{connected}-{is_busy}").into()), window, cx)
                        .with_variant(if connected { ButtonVariant::Secondary } else { ButtonVariant::Primary })
                        .label(if is_busy { tr("Working...") } else if connected { tr("Disconnect") } else { tr("Connect") })
                        .tooltip("Node negotiation runs automatically when the session connects.")
                        .disabled(is_busy || another_connected)
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_omron_fins_connection(cx)))))
    }

    fn render_omron_fins_operation_panel(
        &self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let write_mode = self.industrial.operation_mode == IndustrialOperationMode::Write;
        let connected = self.industrial.connected_protocol == Some(ProtocolId::OmronFins);
        let last_result = self.industrial.last_result.clone();
        v_flex()
            .flex_1()
            .h_full()
            .min_w(px(620.))
            .min_h_0()
            .border_1()
            .border_color(cx.theme().border)
            .rounded(cx.theme().radius)
            .overflow_hidden()
            .child(
                self.workspace_tabs("omron-fins-operation-tabs", self.industrial.operation_mode as usize)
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
                "render_omron_fins_operation_panel-body",
                v_flex()
                    .min_h_full()
                    .flex_shrink_0()
                    .child(
                        v_flex()
                            .flex_shrink_0()
                            .p(PANEL_PADDING)
                            .gap(WORKSPACE_GAP)
                            .child(
                                h_flex()
                                    .w_full()
                                    .min_w_0()
                                    .gap(WORKSPACE_GAP)
                                    .items_end()
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w(px(130.))
                                            .gap_1()
                                            .child(self.render_box_title(cx, "Memory area"))
                                            .child(
                                                Select::new(&self.industrial.fins_area_select)
                                                    .w_full(),
                                            ),
                                    )
                                    .child(
                                        v_flex()
                                            .w(px(90.))
                                            .gap_1()
                                            .child(self.render_box_title(cx, "Bank (EM)"))
                                            .child(Input::new(&self.industrial.fins_bank_input)),
                                    )
                                    .child(
                                        v_flex()
                                            .w(px(110.))
                                            .gap_1()
                                            .child(self.render_box_title(cx, "Word address"))
                                            .child(Input::new(&self.industrial.fins_address_input)),
                                    )
                                    .child(
                                        v_flex()
                                            .w(px(86.))
                                            .gap_1()
                                            .child(self.render_box_title(cx, "Bit (Bool)"))
                                            .child(Input::new(&self.industrial.fins_bit_input)),
                                    )
                                    .child(
                                        v_flex()
                                            .w(px(130.))
                                            .gap_1()
                                            .child(self.render_box_title(cx, "Data type"))
                                            .child(
                                                Select::new(&self.industrial.fins_data_type_select)
                                                    .w_full(),
                                            ),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .w_full()
                                    .min_w_0()
                                    .gap(WORKSPACE_GAP)
                                    .items_end()
                                    .child(if write_mode {
                                        v_flex()
                                            .flex_1()
                                            .min_w(px(220.))
                                            .gap_1()
                                            .child(
                                                self.render_box_title(
                                                    cx,
                                                    "Value (bytes accept lists)",
                                                ),
                                            )
                                            .child(
                                                Input::new(&self.industrial.fins_value_input)
                                                    .cleanable(true)
                                                    .w_full(),
                                            )
                                            .into_any_element()
                                    } else {
                                        v_flex()
                                            .w(px(150.))
                                            .gap_1()
                                            .child(self.render_box_title(cx, "Quantity"))
                                            .child(Input::new(&self.industrial.fins_quantity_input))
                                            .into_any_element()
                                    })
                                    .child(
                                        Button::new(gpui_kit::ElementId::Name(
                                            format!(
                                                "omron-fins-execute-{}-{}",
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
                                        .on_click(
                                            cx.listener(|this, _, _, cx| {
                                                this.execute_omron_fins_operation(cx);
                                            }),
                                        ),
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
                                            "omron-fins-latest-value",
                                            format!("```json\n{}\n```", last_result.value))
                                        .scrollable(true)
                                        .selectable(true),
                                    )
                                    .into_any_element()
                            } else {
                                self.render_empty_state(
                                    cx,
                                    "No Omron FINS value yet",
                                    "Connect and read or write a PLC memory address.",
                                )
                                .into_any_element()
                            }),
                    ),
            ))
    }

    }
