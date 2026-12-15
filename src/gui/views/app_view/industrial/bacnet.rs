use super::*;

impl RustmanAppView {
    pub(super) fn render_industrial_bacnet(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        v_flex()
            .flex_1()
            .min_h_0()
            .gap(WORKSPACE_GAP)
            .child(self.render_bacnet_connection_bar(window, cx))
            .child(self.workspace_tabs("bacnet-workspace-switch", usize::from(!self.industrial.bacnet_visible))
                .child(Tab::new().label(tr("Browse & Monitor")))
                .child(Tab::new().label(tr("Read / Write Property")))
                .on_click(cx.listener(|this,index:&usize,_,cx| { this.industrial.bacnet_visible = *index == 0; cx.notify(); })))
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .items_start()
                    .gap(WORKSPACE_GAP)
                    .child(if self.industrial.bacnet_visible {
                        div().size_full().min_h_0().min_w_0().child(self.industrial.bacnet.clone()).into_any_element()
                    } else { self.render_bacnet_operation_panel(window, cx).into_any_element() }),
            )
            .child(self.render_industrial_log_panel(IndustrialOwner::Client, window, cx))
    }

    fn render_bacnet_connection_bar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_busy = self.industrial.operation_pending;
        let connected = self.industrial.connected_protocol == Some(ProtocolId::BacnetIp);
        let another_connected = self.industrial.connected && !connected;
        ui_layout::connection_row()
            .p(PANEL_PADDING)
            .gap_2()
            .items_end().flex_wrap()
            .border_1()
            .border_color(cx.theme().border)
            .rounded(cx.theme().radius)
            .bg(cx.theme().secondary)
            .child(connection_field("Device IPv4 address", ConnectionWidth::text("192.168.100.100", 280.).accessory(),
                Input::new(&self.industrial.bacnet_host_input).with_size(FORM_CONTROL_SIZE).w_full().cleanable(true).disabled(connected), window, cx))
            .child(connection_field("UDP port", ConnectionWidth::text("65535", 88.),
                Input::new(&self.industrial.bacnet_port_input).with_size(FORM_CONTROL_SIZE).w_full().disabled(connected), window, cx))
            .child(connection_field("Timeout ms", ConnectionWidth::text("30000", 100.),
                Input::new(self.industrial.client_timeout(IndustrialMode::Bacnet)).with_size(FORM_CONTROL_SIZE).w_full().disabled(connected), window, cx))

            .child(
                connection_action(gpui_kit::ElementId::Name(
                    format!("bacnet-connect-{connected}-{is_busy}").into(),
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
                    this.toggle_bacnet_connection(cx);
                })),
            )
    }

    fn render_bacnet_operation_panel(
        &self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let write_mode = self.industrial.operation_mode == IndustrialOperationMode::Write;
        let relinquish = self.industrial.bacnet_data_type_select.read(cx).selected_value().copied() == Some("Null (relinquish)");
        let connected = self.industrial.connected_protocol == Some(ProtocolId::BacnetIp);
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
                self.workspace_tabs("bacnet-operation-tabs", self.industrial.operation_mode as usize)
                    .on_click(cx.listener(|this, index: &usize, _, cx| {
                        this.set_industrial_operation_mode(
                            IndustrialOperationMode::from_index(*index),
                            cx,
                        );
                    }))
                    .child(Tab::new().label(tr("Read Property")))
                    .child(Tab::new().label(tr("Write Property"))),
            )
            .child(fill_scroll_viewport(
                "render_bacnet_operation_panel-body",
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
                                            .min_w(px(150.))
                                            .gap_1()
                                            .child(self.render_box_title(cx, "Object type"))
                                            .child(
                                                Select::new(
                                                    &self.industrial.bacnet_object_type_select,
                                                )
                                                .w_full(),
                                            ),
                                    )
                                    .child(
                                        v_flex()
                                            .w(px(110.))
                                            .gap_1()
                                            .child(self.render_box_title(cx, "Instance"))
                                            .child(Input::new(
                                                &self.industrial.bacnet_instance_input,
                                            )),
                                    )
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w(px(150.))
                                            .gap_1()
                                            .child(self.render_box_title(cx, "Property"))
                                            .child(
                                                Select::new(
                                                    &self.industrial.bacnet_property_select,
                                                )
                                                .w_full(),
                                            ),
                                    )
                                    .child(
                                        Button::new(gpui_kit::ElementId::Name(
                                            format!(
                                                "bacnet-execute-{}-{}",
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
                                            if relinquish { "Relinquish" } else { "Write" }
                                        } else {
                                            "Read"
                                        })
                                        .disabled(!connected || self.industrial.operation_pending)
                                        .on_click(
                                            cx.listener(|this, _, _, cx| {
                                                this.execute_bacnet_operation(cx);
                                            }),
                                        ),
                                    ),
                            )
                            .when(write_mode, |this| {
                                this.child(
                                    h_flex()
                                        .w_full()
                                        .min_w_0()
                                        .gap(WORKSPACE_GAP)
                                        .items_end()
                                        .child(
                                            v_flex()
                                                .w(px(180.))
                                                .gap_1()
                                                .child(
                                                    self.render_box_title(cx, "Application type"),
                                                )
                                                .child(
                                                    Select::new(
                                                        &self.industrial.bacnet_data_type_select,
                                                    )
                                                    .w_full(),
                                                ),
                                        )
                                        .child(
                                            v_flex()
                                                .w(px(100.))
                                                .gap_1()
                                                .child(self.render_box_title(cx, "Priority"))
                                                .child(Input::new(
                                                    &self.industrial.bacnet_priority_input,
                                                )),
                                        )
                                        .child(
                                            v_flex()
                                                .flex_1()
                                                .min_w(px(180.))
                                                .gap_1()
                                                .child(self.render_box_title(cx, "Value"))
                                                .child(
                                                    Input::new(&self.industrial.bacnet_value_input)
                                                        .cleanable(true)
                                                        .disabled(relinquish),
                                                ),
                                        ),
                                )
                            }),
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
                                            "bacnet-latest-value",
                                            format!("```json\n{}\n```", last_result.value))
                                        .scrollable(true)
                                        .selectable(true),
                                    )
                                    .into_any_element()
                            } else {
                                self.render_empty_state(
                                    cx,
                                    "No BACnet value yet",
                                    "Connect and read or write an object property.",
                                )
                                .into_any_element()
                            }),
                    ),
            ))
    }

    }
