//! Industrial service connection dialog and read-only summary.
use super::*;

struct IndustrialConnectionDialog {
    parent: Entity<RustmanAppView>,
    mode: IndustrialMode,
}

impl Render for IndustrialConnectionDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let parent = self.parent.read(cx);
        let locked = parent.industrial.service_pending || parent.industrial.simulator.is_some();
        let input = |label: &'static str, field: &Entity<InputState>| {
            v_flex()
                .min_w_0()
                .gap_1()
                .child(Label::new(tr(label)).id(format!("service-input-{}", field.entity_id())).text_xs().text_color(cx.theme().muted_foreground))
                .child(Input::new(field).with_size(FORM_CONTROL_SIZE).w_full().disabled(locked))
        };
        let select = |label: &'static str, field: &Entity<SelectState<SearchableVec<&'static str>>>| {
            v_flex()
                .min_w_0()
                .gap_1()
                .child(Label::new(tr(label)).id(format!("service-select-{}", field.entity_id())).text_xs().text_color(cx.theme().muted_foreground))
                .child(Select::new(field).with_size(FORM_CONTROL_SIZE).w_full().disabled(locked))
        };
        let parent_entity = self.parent.clone();
        let modbus_rtu = parent.modbus_is_rtu(true);
        let mode = self.mode;

        v_flex()
            .w_full()
            .min_w_0()
            .gap(WORKSPACE_GAP)
            .when(mode == IndustrialMode::Modbus, |this| {
                let parent_entity = parent_entity.clone();
                this.child(
                    ButtonGroup::new("industrial-dialog-modbus-transport")
                        .with_size(FORM_CONTROL_SIZE)
                        .compact()
                        .outline()
                        .disabled(locked)
                        .child(Button::new("industrial-dialog-modbus-tcp").label("TCP").selected(!modbus_rtu))
                        .child(Button::new("industrial-dialog-modbus-rtu").label("RTU").selected(modbus_rtu))
                        .on_click(move |indices: &Vec<usize>, _, cx| {
                            if let Some(index) = indices.last() {
                                parent_entity.update(cx, |this, cx| {
                                    this.set_modbus_transport(
                                        true,
                                        if *index == 1 {
                                            ModbusTransport::Rtu
                                        } else {
                                            ModbusTransport::Tcp
                                        },
                                        cx,
                                    );
                                });
                            }
                        }),
                )
            })
            .when(mode == IndustrialMode::Modbus && !modbus_rtu, |this| {
                this.child(input("Listen address (IP:port)", &parent.industrial.simulator_bind_input))
            })
            .when(mode == IndustrialMode::Modbus && modbus_rtu, |this| {
                let serial = &parent.industrial.modbus_server_serial;
                this.child(
                    ui_layout::connection_row()
                        .child(connection_field("Serial device", ConnectionWidth::text("/dev/cu.usbserial-0000", 320.),
                            Input::new(&serial.device).with_size(FORM_CONTROL_SIZE).w_full().disabled(locked), window, cx))
                        .child(connection_field("Device mode", ConnectionWidth::text("Native device", 160.).accessory(),
                            Select::new(&serial.mode).with_size(FORM_CONTROL_SIZE).w_full().disabled(locked), window, cx))
                        .child(connection_field("Baud rate", ConnectionWidth::text("115200", 96.),
                            Input::new(&serial.baud).with_size(FORM_CONTROL_SIZE).w_full().disabled(locked), window, cx))
                        .child(connection_field("Parity", ConnectionWidth::text("None", 96.).accessory(),
                            Select::new(&serial.parity).with_size(FORM_CONTROL_SIZE).w_full().disabled(locked), window, cx))
                        .child(connection_field("Stop bits", ConnectionWidth::text("2", 80.).accessory(),
                            Select::new(&serial.stop).with_size(FORM_CONTROL_SIZE).w_full().disabled(locked), window, cx)),
                )
            })
            .when(mode == IndustrialMode::Modbus, |this| {
                this.child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .gap_2()
                        .child(div().flex_1().min_w_0().child(input("Memory size", &parent.industrial.simulator_memory_input)))
                        .child(div().w(px(120.)).child(input("Delay (ms)", &parent.industrial.simulator_delay_input)))
                        .child(div().w(px(170.)).child(input("Reject every Nth request", &parent.industrial.simulator_reject_input))),
                )
            })
            .when(mode == IndustrialMode::OpcUa, |this| {
                this.child(input("Bind address", &parent.industrial.opcua_simulator_bind_input))
                    .child(input("Endpoint path", &parent.industrial.opcua_simulator_path_input))
                    .child(Label::new(tr("Generation is configured per point in the data model.")).text_xs().text_color(cx.theme().muted_foreground))
            })
            .when(mode == IndustrialMode::EthernetIp, |this| {
                this.child(input("Bind address", &parent.industrial.ethernet_ip_simulator_bind_input))
            })
            .when(mode == IndustrialMode::Bacnet, |this| {
                this.child(input("Bind address", &parent.industrial.bacnet_simulator_bind_input))
                    .child(input("Device instance", &parent.industrial.bacnet_simulator_device_input))
            })
            .when(mode == IndustrialMode::SiemensS7, |this| {
                this.child(input("Bind address", &parent.industrial.s7_simulator_bind_input))
                    .child(
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .gap_2()
                            .child(div().flex_1().min_w_0().child(input("Memory size", &parent.industrial.s7_simulator_memory_input)))
                            .child(div().w(px(130.)).child(input("Max clients", &parent.industrial.s7_simulator_connections_input))),
                    )
            })
            .when(mode == IndustrialMode::OmronFins, |this| {
                this.child(input("Bind address", &parent.industrial.fins_simulator_bind_input))
                    .child(
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .gap_2()
                            .child(div().flex_1().min_w_0().child(input("Memory words", &parent.industrial.fins_simulator_memory_input)))
                            .child(div().w(px(130.)).child(input("Max clients", &parent.industrial.fins_simulator_connections_input))),
                    )
                    .child(input("Server node", &parent.industrial.fins_simulator_node_input))
                    .child(select("32/64-bit word order", &parent.industrial.fins_simulator_word_order_select))
            })
            .when(mode == IndustrialMode::MitsubishiMc, |this| {
                this.child(input("Bind address", &parent.industrial.mc_simulator_bind_input))
                    .child(
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .gap_2()
                            .child(div().flex_1().min_w_0().child(input("Memory points", &parent.industrial.mc_simulator_memory_input)))
                            .child(div().w(px(130.)).child(input("Max clients", &parent.industrial.mc_simulator_connections_input))),
                    )
                    .child(Label::new("The service accepts Binary 3E and 4E frames automatically. Select the PLC profile independently in the client.").text_xs().text_color(cx.theme().muted_foreground))
            })
            .when(mode == IndustrialMode::Iec104, |this| {
                let parent_entity = parent_entity.clone();
                this.child(input("Bind IPv4:port (0 = auto)", &parent.industrial.iec104_simulator_bind))
                    .child(input("Initial quality mask (decimal)", &parent.industrial.iec104_station_inputs["quality"]))
                    .child(
                        Checkbox::new("industrial-dialog-iec104-controls")
                            .label(tr("Allow direct controls"))
                            .checked(parent.industrial.iec104_station_controls)
                            .disabled(locked)
                            .on_click(move |checked: &bool, _, cx| {
                                parent_entity.update(cx, |this, cx| {
                                    this.industrial.iec104_station_controls = *checked;
                                    this.schedule_gui_session_save(cx);
                                    cx.notify();
                                });
                            }),
                    )
                    .child(Label::new("Local generation remains independent of remote control permissions.").text_xs().text_color(cx.theme().muted_foreground))
            })
            .when(mode == IndustrialMode::Dlt645, |this| {
                let fields = &parent.industrial.dlt645_service_connection;
                let serial = fields.serial;
                let transport_parent = parent_entity.clone();
                let virtual_port_parent = parent_entity.clone();
                this.child(
                    ButtonGroup::new("industrial-dialog-dlt645-transport")
                        .with_size(FORM_CONTROL_SIZE)
                        .compact()
                        .outline()
                        .disabled(locked)
                        .child(Button::new("industrial-dialog-dlt645-tcp").label("TCP").selected(!serial))
                        .child(Button::new("industrial-dialog-dlt645-serial").label(tr("Serial")).selected(serial))
                        .on_click(move |indices: &Vec<usize>, _, cx| {
                            if let Some(index) = indices.last() {
                                transport_parent.update(cx, |this, cx| {
                                    this.industrial.dlt645_service_connection.set_serial(*index == 1);
                                    cx.notify();
                                });
                            }
                        }),
                )
                .when(!serial, |this| {
                    this.child(
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .gap_2()
                            .child(div().flex_1().min_w_0().child(input("Bind address", fields.input("host"))))
                            .child(div().w(px(130.)).child(input("TCP port", fields.input("port"))))
                            .child(div().w(px(130.)).child(input("Timeout ms", fields.input("timeout")))),
                    )
                })
                .when(serial, |this| {
                    this.child(
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .gap_2()
                            .child(div().flex_1().min_w_0().child(input("Serial device", fields.input("device"))))
                            .child(div().w(px(130.)).child(input("Baud rate", fields.input("baud"))))
                            .child(div().w(px(130.)).child(select("Parity", fields.parity())))
                            .child(div().w(px(100.)).child(select("Stop bits", fields.stop_bits())))
                            .child(
                                Checkbox::new("industrial-dialog-dlt645-virtual")
                                    .label(tr("Virtual PTY"))
                                    .checked(fields.virtual_port())
                                    .disabled(locked)
                                    .on_click(move |checked: &bool, _, cx| {
                                        virtual_port_parent.update(cx, |this, cx| {
                                            this.industrial.dlt645_service_connection.set_virtual_port(*checked);
                                            cx.notify();
                                        });
                                    }),
                            ),
                    )
                })
            })
    }
}

impl RustmanAppView {
    pub(super) fn render_industrial_connection_summary(
        &self,
        mode: IndustrialMode,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let running = self.industrial.simulator.as_ref().is_some_and(|simulator| {
            simulator.protocol == industrial_protocol_id(mode)
                || (mode == IndustrialMode::Modbus && simulator.protocol == ProtocolId::ModbusRtu)
        });
        let another_running = self.industrial.simulator.is_some() && !running;
        let summary = if running {
            self.industrial.simulator.as_ref()
                .map(crate::gui::industrial::service_address::service_address)
                .transpose().unwrap_or_else(Some)
                .unwrap_or_default()
        } else {
            self.industrial_simulator_connection_summary(mode, cx)
        };

        v_flex()
            .w_full()
            .flex_shrink_0()
            .p_2()
            .gap_1()
            .border_1()
            .border_color(cx.theme().border)
            .rounded(cx.theme().radius)
            .bg(cx.theme().secondary)
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        h_flex()
                            .min_w_0()
                            .gap_2()
                            .items_center()
                            .child(Icon::new(IconName::Settings2).size(px(15.)))
                            .child(Label::new(tr("Connection")).text_sm())
                            .child(
                                Label::new(tr(if running {
                                    "Running"
                                } else if another_running {
                                    "Another service is running"
                                } else {
                                    "Ready to configure"
                                }))
                                .text_xs()
                                .text_color(if running {
                                    cx.theme().success
                                } else {
                                    cx.theme().muted_foreground
                                }),
                            ),
                    )
                    .child(
                        Button::new(("industrial-connection-summary", mode as usize))
                            .small()
                            .ghost()
                            .icon(IconName::Settings2)
                            .label(tr("Edit"))
                            .disabled(self.local_services.industrial_points_table.read(cx).delegate().editing.is_some())
                            .tooltip(if running {
                                "View the running service connection; stop it before editing"
                            } else if another_running {
                                "Another industrial service is running"
                            } else {
                                "Edit local service connection settings"
                            })
                            .on_click(cx.listener(move |this, _, _window, cx| {
                                this.open_industrial_connection_dialog(mode, cx);
                            })),
                    ),
            )
            .child(
                Label::new(summary)
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .truncate(),
            )
            .child(Label::new(tr(capabilities::service_limits(mode)))
                .text_xs().text_color(cx.theme().muted_foreground).whitespace_normal())
    }

    fn industrial_simulator_connection_summary(
        &self,
        mode: IndustrialMode,
        cx: &Context<Self>,
    ) -> String {
        let value = |input: &Entity<InputState>| input.read(cx).value().trim().to_string();
        match mode {
            IndustrialMode::Snmp => "SNMP agent service unavailable".into(),
            IndustrialMode::Modbus => {
                let transport = if self.modbus_is_rtu(true) { "RTU" } else { "TCP" };
                if transport == "RTU" {
                    format!("Modbus {transport} · {}", value(&self.industrial.modbus_server_serial.device))
                } else {
                    format!("Modbus {transport} · {}", value(&self.industrial.simulator_bind_input))
                }
            }
            IndustrialMode::OpcUa => format!(
                "OPC UA · opc.tcp://{}{}",
                value(&self.industrial.opcua_simulator_bind_input),
                value(&self.industrial.opcua_simulator_path_input)
            ),
            IndustrialMode::EthernetIp => format!(
                "EtherNet/IP · {}",
                value(&self.industrial.ethernet_ip_simulator_bind_input)
            ),
            IndustrialMode::Bacnet => format!(
                "BACnet/IP · {} · device {}",
                value(&self.industrial.bacnet_simulator_bind_input),
                value(&self.industrial.bacnet_simulator_device_input)
            ),
            IndustrialMode::SiemensS7 => format!(
                "Siemens S7 · {}",
                value(&self.industrial.s7_simulator_bind_input)
            ),
            IndustrialMode::OmronFins => format!(
                "Omron FINS · {} · node {}",
                value(&self.industrial.fins_simulator_bind_input),
                value(&self.industrial.fins_simulator_node_input)
            ),
            IndustrialMode::MitsubishiMc => format!(
                "Mitsubishi MC · {}",
                value(&self.industrial.mc_simulator_bind_input)
            ),
            IndustrialMode::Iec104 => format!(
                "IEC 104 · {} · quality {}",
                value(&self.industrial.iec104_simulator_bind),
                value(&self.industrial.iec104_station_inputs["quality"])
            ),
            IndustrialMode::Dlt645 => {
                let fields = &self.industrial.dlt645_service_connection;
                let transport = if fields.serial { "Serial" } else { "TCP" };
                let endpoint = if fields.serial {
                    value(fields.input("device"))
                } else {
                    format!("{}:{}", value(fields.input("host")), value(fields.input("port")))
                };
                format!("DL/T 645 · {transport} · {endpoint}")
            }
        }
    }

    pub(super) fn open_industrial_connection_dialog(
        &mut self,
        mode: IndustrialMode,
        cx: &mut Context<Self>,
    ) {
        if self.local_services.industrial_points_table.read(cx).delegate().editing.is_some() {
            self.set_local_error_message("Submit or cancel the current cell first", cx);
            return;
        }
        let parent = cx.entity();
        let body = cx.new(|_| IndustrialConnectionDialog {
            parent,
            mode,
        });
        self.open_deferred_dialog(cx, move |dialog, window, _cx| {
            let layout = ui_layout::DialogLayout::new(window.viewport_size(), px(760.));
            let form_height = match mode {
                IndustrialMode::Snmp => px(100.),
                IndustrialMode::EthernetIp => px(72.),
                IndustrialMode::OpcUa | IndustrialMode::Bacnet | IndustrialMode::SiemensS7 => px(160.),
                IndustrialMode::Modbus | IndustrialMode::MitsubishiMc | IndustrialMode::Iec104 => px(200.),
                IndustrialMode::OmronFins | IndustrialMode::Dlt645 => px(280.),
            };
            layout
                .frame(dialog)
                .title(tr("{protocol} connection").replace("{protocol}", mode.label()))
                .child(
                    Label::new(
                        "Connection settings are part of the selected profile. Apply edits here, then use Save in the profile toolbar to persist them.",
                    )
                    .text_sm()
                    .whitespace_normal(),
                )
                .child(layout.scrolling_form(form_height).child(body.clone()))
                .child(
                    h_flex()
                        .w_full()
                        .justify_end()
                        .pt_3()
                        .child(
                            Button::new("industrial-connection-done")
                                .primary()
                                .label(tr("Done"))
                                .on_click(|_, window, cx| window.close_dialog(cx)),
                        ),
                )
        });
    }

}
