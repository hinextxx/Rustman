use super::*;

impl RustmanAppView {
    pub(super) fn render_industrial_siemens_s7(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        v_flex()
            .flex_1()
            .min_h_0()
            .gap(WORKSPACE_GAP)
            .child(self.render_siemens_s7_connection_bar(window, cx))
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .items_start()
                    .gap(WORKSPACE_GAP)
                    .child(self.render_point_workspace(self.render_siemens_s7_operation_panel(window, cx).into_any_element(), window, cx)),
            )
            .child(self.render_industrial_log_panel(IndustrialOwner::Client, window, cx))
    }

    fn render_siemens_s7_connection_bar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_busy = self.industrial.operation_pending;
        let connected = self.industrial.connected_protocol == Some(ProtocolId::SiemensS7);
        let another_connected = self.industrial.connected && !connected;
        ui_layout::connection_row()
            .p(PANEL_PADDING)
            .gap_2()
            .items_end().flex_wrap()
            .border_1()
            .border_color(cx.theme().border)
            .rounded(cx.theme().radius)
            .bg(cx.theme().secondary)
            .child(connection_field("PLC host", ConnectionWidth::text("192.168.100.100", 280.).accessory(),
                Input::new(&self.industrial.s7_host_input).with_size(FORM_CONTROL_SIZE).w_full().cleanable(true).disabled(connected), window, cx))
            .child(connection_field("Port", ConnectionWidth::text("65535", 88.),
                Input::new(&self.industrial.s7_port_input).with_size(FORM_CONTROL_SIZE).w_full().disabled(connected), window, cx))
            .child(connection_field("Rack", ConnectionWidth::text("255", 72.),
                Input::new(&self.industrial.s7_rack_input).with_size(FORM_CONTROL_SIZE).w_full().disabled(connected), window, cx))
            .child(connection_field("Slot", ConnectionWidth::text("255", 72.),
                Input::new(&self.industrial.s7_slot_input).with_size(FORM_CONTROL_SIZE).w_full().disabled(connected), window, cx))
            .child(connection_field("Connection", ConnectionWidth::text("S7 Basic", 120.).accessory(),
                Select::new(&self.industrial.s7_connection_type_select).with_size(FORM_CONTROL_SIZE).w_full().disabled(connected), window, cx))
            .child(connection_field("Timeout ms", ConnectionWidth::text("30000", 100.),
                Input::new(self.industrial.client_timeout(IndustrialMode::SiemensS7)).with_size(FORM_CONTROL_SIZE).w_full().disabled(connected), window, cx))

            .child(
                connection_action(gpui_kit::ElementId::Name(
                    format!("siemens-s7-connect-{connected}-{is_busy}").into(),
                ), window, cx)
                .with_variant(if connected {
                    ButtonVariant::Secondary
                } else {
                    ButtonVariant::Primary
                })
                .label(if is_busy {
                    tr("Working...")
                } else if connected {
                    tr("Disconnect")
                } else {
                    tr("Connect")
                })
                .disabled(is_busy || another_connected)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.toggle_siemens_s7_connection(cx);
                })),
            )
    }

    fn render_siemens_s7_operation_panel(
        &self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let write_mode = self.industrial.operation_mode == IndustrialOperationMode::Write;
        let connected = self.industrial.connected_protocol == Some(ProtocolId::SiemensS7);
        let last_result = self.industrial.last_result.clone();
        v_flex()
            .flex_1()
            .h_full()
            .min_w(px(560.))
            .min_h_0()
            .border_1()
            .border_color(cx.theme().border)
            .rounded(cx.theme().radius)
            .overflow_hidden()
            .child(
                self.workspace_tabs("siemens-s7-operation-tabs", self.industrial.operation_mode as usize)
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
                "render_siemens_s7_operation_panel-body",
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
                                                Select::new(&self.industrial.s7_area_select)
                                                    .w_full(),
                                            ),
                                    )
                                    .child(
                                        v_flex()
                                            .w(px(90.))
                                            .gap_1()
                                            .child(self.render_box_title(cx, "DB number"))
                                            .child(Input::new(&self.industrial.s7_db_input)),
                                    )
                                    .child(
                                        v_flex()
                                            .w(px(110.))
                                            .gap_1()
                                            .child(self.render_box_title(cx, "Byte offset"))
                                            .child(Input::new(&self.industrial.s7_offset_input)),
                                    )
                                    .child(
                                        v_flex()
                                            .w(px(80.))
                                            .gap_1()
                                            .child(self.render_box_title(cx, "Bit (Bool)"))
                                            .child(Input::new(&self.industrial.s7_bit_input)),
                                    )
                                    .child(
                                        v_flex()
                                            .w(px(130.))
                                            .gap_1()
                                            .child(self.render_box_title(cx, "Data type"))
                                            .child(
                                                Select::new(&self.industrial.s7_data_type_select)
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
                                            .min_w(px(200.))
                                            .gap_1()
                                            .child(
                                                self.render_box_title(
                                                    cx,
                                                    "Value (bytes accept lists)",
                                                ),
                                            )
                                            .child(
                                                Input::new(&self.industrial.s7_value_input)
                                                    .cleanable(true)
                                                    .w_full(),
                                            )
                                            .into_any_element()
                                    } else {
                                        v_flex()
                                            .w(px(150.))
                                            .gap_1()
                                            .child(self.render_box_title(cx, "Quantity"))
                                            .child(Input::new(&self.industrial.s7_quantity_input))
                                            .into_any_element()
                                    })
                                    .child(
                                        Button::new(gpui_kit::ElementId::Name(
                                            format!(
                                                "siemens-s7-execute-{}-{}",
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
                                                this.execute_siemens_s7_operation(cx);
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
                                            "siemens-s7-latest-value",
                                            format!("```json\n{}\n```", last_result.value))
                                        .scrollable(true)
                                        .selectable(true),
                                    )
                                    .into_any_element()
                            } else {
                                self.render_empty_state(
                                    cx,
                                    "No Siemens S7 value yet",
                                    "Connect and read or write a PLC memory address.",
                                )
                                .into_any_element()
                            }),
                    ),
            ))
    }

    }
