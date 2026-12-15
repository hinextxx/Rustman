use gpui_kit::component::label::Label;
use gpui_kit::component::button::ButtonGroup;
use gpui_kit::component::WindowExt as _;
pub(super) mod workspace;

use super::*;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::Input;
use gpui_kit::component::list::ListItem;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::select::{SearchableVec, Select, SelectState};
use gpui_kit::component::table::DataTable;
use gpui_kit::component::text::TextView;
use gpui_kit::component::{Disableable, StyledExt};
use gpui_kit::StatefulInteractiveElement;
use crate::gui::session::modbus::ModbusTransport;
use rustman_iot_api::ProtocolId;

pub(super) mod logs;
mod point_toolbar;
mod point_filter;
mod bacnet;
mod ethernet_ip;
mod iec104;
mod dlt645;
mod mitsubishi_mc;
mod omron_fins;
mod siemens_s7;
pub(super) mod simulation;
pub(super) mod table;
pub(super) mod capabilities;
mod connection;


pub(super) fn industrial_protocol_id(mode: IndustrialMode) -> ProtocolId {
    match mode {
        IndustrialMode::Modbus => ProtocolId::ModbusTcp,
        IndustrialMode::OpcUa => ProtocolId::OpcUa,
        IndustrialMode::EthernetIp => ProtocolId::EthernetIp,
        IndustrialMode::Bacnet => ProtocolId::BacnetIp,
        IndustrialMode::Iec104 => ProtocolId::Iec104,
        IndustrialMode::Dlt645 => ProtocolId::Dlt645,
        IndustrialMode::Snmp => ProtocolId::Snmp,
        IndustrialMode::SiemensS7 => ProtocolId::SiemensS7,
        IndustrialMode::OmronFins => ProtocolId::OmronFins,
        IndustrialMode::MitsubishiMc => ProtocolId::MitsubishiMc,
    }
}

fn industrial_simulator_type_help(mode: IndustrialMode) -> &'static str {
    match mode {
        IndustrialMode::Snmp => "SNMP agent service unavailable",
        IndustrialMode::Modbus => "bool, uint/int 16/32/64, float32/64",
        IndustrialMode::Dlt645 => "Read-only: float64 energy (two decimal places) or bytes. Target meter:DI; for example 000000000011:00010000.",
        IndustrialMode::Iec104 => "bool, double-point (0..3), int16, float32; target CA:IOA. Direct controls also require explicit station enablement.",
        IndustrialMode::OpcUa => {
            "bool, byte, int16, uint16, int32, uint32, int64, uint64, float, double, string, bytes"
        }
        IndustrialMode::EthernetIp => "bool, dint, real, string, udt, dint[], real[]",
        IndustrialMode::Bacnet => "bool, int32, uint32, real, double, string, bytes",
        IndustrialMode::SiemensS7 | IndustrialMode::OmronFins | IndustrialMode::MitsubishiMc => {
            "bool, byte, int16, uint16, int32, uint32, int64, uint64, float32, float64, bytes"
        }
    }
}


impl RustmanAppView {
    fn render_industrial_result_header(&self, cx: &Context<Self>) -> impl IntoElement {
        v_flex().flex_shrink_0()
            .child(self.render_section_header(cx, "Last operation result", div()))
            .when_some(self.industrial.last_result.as_ref(), |header, result| {
                header.child(Label::new(result.description.clone()).text_sm().px(PANEL_PADDING))
                    .child(Label::new(if result.retained {
                        "Retained previous result; no new successful result. Writes require a separate readback."
                    } else {
                        "Completed operation response. A write acknowledgement is not independent readback."
                    }).text_xs().whitespace_normal().px(PANEL_PADDING).text_color(cx.theme().muted_foreground))
            })
    }

    fn render_point_workspace(
        &self,
        operation: AnyElement,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let protocol =
            if self.industrial.mode == IndustrialMode::Modbus && self.modbus_is_rtu(false) {
                ProtocolId::ModbusRtu
            } else {
                industrial_protocol_id(self.industrial.mode)
            };
        self.industrial
            .points
            .update(cx, |view, cx| view.protocol(protocol, window, cx));
        v_flex()
            .size_full()
            .min_w_0()
            .min_h_0()
            .child(
                self.workspace_tabs("industrial-point-workspace-tabs", usize::from(self.industrial.points_visible))
                    .child(Tab::new().label(tr("Read / Write")))
                    .child(Tab::new().label(tr("Point lists")))
                    .on_click(cx.listener(|this, index: &usize, _, cx| {
                        let points_visible = *index == 1;
                        if this.industrial.points_visible == points_visible {
                            return;
                        }
                        if !this.ensure_point_cells_finished(cx) {
                            return;
                        }
                        if this.industrial.points.read(cx).has_pending_write() {
                            this.set_local_toast_message("Wait for pending write result before switching views", cx);
                            return;
                        }
                        if this.industrial.operation_pending {
                            this.set_local_error_message("Wait for the pending client operation before switching views", cx);
                            return;
                        }
                        this.industrial.points.update(cx, |view, cx| view.stop(cx));
                        this.industrial.points_visible = points_visible;
                        cx.notify();
                    })),
            )
            .child(div().flex_1().min_w_0().min_h_0().overflow_hidden().child(
                if self.industrial.points_visible {
                    self.industrial.points.clone().into_any_element()
                } else {
                    operation
                },
            ))
    }

    pub(super) fn render_industrial_module(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        v_flex()
            .flex_1()
            .h_full()
            .min_w_0()
            .min_h_0()
            .bg(cx.theme().background)
            .child(self.render_app_header(cx))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .p(PANEL_PADDING)
                    .gap(WORKSPACE_GAP)
                    .child(
                        div()
                            .border_b_1()
                            .border_color(cx.theme().border)
                            .bg(cx.theme().tab_bar)
                            .child(
                                self.workspace_tabs("industrial-protocol-tabs", self.industrial.mode as usize)
                                    .bg(cx.theme().tab_bar)
                                    .on_click(cx.listener(|this, index: &usize, _, cx| {
                                        this.set_industrial_mode(
                                            IndustrialMode::from_index(*index),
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
                    .child(match self.industrial.mode {
                        IndustrialMode::Iec104 => self.industrial.iec104.clone().into_any_element(),
                        IndustrialMode::Dlt645 => self.industrial.dlt645.clone().into_any_element(),
                        IndustrialMode::Snmp => self.industrial.snmp.clone().into_any_element(),
                        IndustrialMode::Modbus => {
                            self.render_industrial_modbus(window, cx).into_any_element()
                        }
                        IndustrialMode::OpcUa => {
                            self.render_industrial_opcua(window, cx).into_any_element()
                        }
                        IndustrialMode::EthernetIp => self
                            .render_industrial_ethernet_ip(window, cx)
                            .into_any_element(),
                        IndustrialMode::Bacnet => {
                            self.render_industrial_bacnet(window, cx).into_any_element()
                        }
                        IndustrialMode::SiemensS7 => self
                            .render_industrial_siemens_s7(window, cx)
                            .into_any_element(),
                        IndustrialMode::OmronFins => self
                            .render_industrial_omron_fins(window, cx)
                            .into_any_element(),
                        IndustrialMode::MitsubishiMc => self
                            .render_industrial_mitsubishi_mc(window, cx)
                            .into_any_element(),
                    }),
            )
    }

    pub(super) fn render_industrial_local_service_panel(
        &self,
        mode: IndustrialMode,
        _window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        v_flex()
            .w_full()
            .h_full()
            .min_w_0()
            .min_h_0()
            .gap(WORKSPACE_GAP)
            .child(
                div()
                    .w_full()
                    .flex_none()
                    .child(self.render_industrial_connection_summary(mode, cx)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .overflow_hidden()
                    .child(self.render_industrial_simulator_data_model(mode, cx)),
            )
            .into_any_element()
    }

    pub(super) fn render_industrial_profile_toolbar(
        &self,
        mode: IndustrialMode,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let cell_pending = self.local_services.industrial_points_table.read(cx).delegate().editing.is_some();
        let running = self.modbus_transport_locked(true) || cell_pending;
        let can_delete = self.local_services.industrial_profiles[&mode].len() > 1;
        let view = cx.entity().clone();
        let duplicate_view = view.clone();
        let reset_view = view.clone();
        let import_view = view.clone();
        let export_view = view.clone();
        let delete_view = view.clone();

        h_flex()
            .w_full()
            .min_w_0()
            .p_2()
            .gap_2()
            .items_end().flex_wrap()
            .border_1()
            .border_color(cx.theme().border)
            .rounded(cx.theme().radius)
            .bg(cx.theme().secondary)
            .child(
                v_flex()
                    .w(px(140.)).min_w(px(140.)).max_w(px(180.))
                    .flex_basis(px(140.)).flex_grow(1.)
                    .gap_1()
                    .child(self.render_box_title(cx, "Profile"))
                    .child(
                        Select::new(&self.local_services.industrial_profile_select)
                            .w_full()
                            .disabled(running),
                    ),
            )
            .child(
                v_flex()
                    .flex_1()
                    .flex_basis(px(130.)).min_w(px(130.))
                    .gap_1()
                    .child(self.render_box_title(cx, "Profile name"))
                    .child(
                        Input::new(&self.local_services.industrial_profile_name_input)
                            .cleanable(true)
                            .disabled(running),
                    ),
            )
            .child(
                Button::new(("industrial-profile-connection", mode as usize))
                    .with_size(FORM_CONTROL_SIZE)
                    .with_variant(ButtonVariant::Secondary)
                    .icon(IconName::Settings2)
                    .label(tr("Connection"))
                    .disabled(cell_pending)
                    .accessibility_label(tr("Edit local industrial service connection settings")).tooltip(tr("Edit local industrial service connection settings"))
                    .on_click(cx.listener(move |this, _, _window, cx| {
                                this.open_industrial_connection_dialog(mode, cx);
                    })),
            )
            .child(
                Button::new(("industrial-profile-save", mode as usize))
                    .with_size(FORM_CONTROL_SIZE)
                    .primary()
                    .icon(IconName::Check)
                    .label(tr("Save"))
                    .disabled(running)
                    .accessibility_label(tr("Save this profile to the Turso-backed workspace")).tooltip(tr("Save this profile to the Turso-backed workspace"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.save_industrial_simulator_profile(window, cx);
                    })),
            )
            .child(
                Button::new(("industrial-profile-new", mode as usize))
                    .with_size(FORM_CONTROL_SIZE)
                    .with_variant(ButtonVariant::Secondary)
                    .icon(IconName::Plus)
                    .label(tr("New"))
                    .disabled(running)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.create_industrial_simulator_profile(window, cx);
                    })),
            )
            .child(
                Button::new(("industrial-profile-menu", mode as usize))
                    .with_size(FORM_CONTROL_SIZE)
                    .ghost()
                    .icon(IconName::Ellipsis)
                    .accessibility_label(tr("Industrial profile actions")).tooltip(tr("Industrial profile actions"))
                    .dropdown_menu_with_anchor(
                        Anchor::TopRight,
                        workspace_menu(self.focus_handle.clone(), move |menu, _, _| {
                            let duplicate_view = duplicate_view.clone();
                            let reset_view = reset_view.clone();
                            let import_view = import_view.clone();
                            let export_view = export_view.clone();
                            let delete_view = delete_view.clone();
                            menu.item(
                                PopupMenuItem::new(tr("Duplicate"))
                                    .icon(IconName::Copy)
                                    .disabled(running)
                                    .on_click(move |_, window, cx| {
                                        duplicate_view.update(cx, |this, cx| {
                                            this.duplicate_industrial_simulator_profile(window, cx);
                                        });
                                    }),
                            )
                            .item(
                                PopupMenuItem::new(tr("Reset to defaults"))
                                    .icon(IconName::Redo2)
                                    .disabled(running)
                                    .on_click(move |_, window, cx| {
                                        reset_view.update(cx, |this, cx| {
                                            this.reset_industrial_simulator_profile(window, cx);
                                        });
                                    }),
                            )
                            .separator()
                            .item(
                                PopupMenuItem::new(tr("Import JSON from clipboard"))
                                    .icon(IconName::ArrowDown)
                                    .disabled(running)
                                    .on_click(move |_, window, cx| {
                                        import_view.update(cx, |this, cx| {
                                            this.import_industrial_simulator_profile(window, cx);
                                        });
                                    }),
                            )
                            .item(
                                PopupMenuItem::new(tr("Export JSON to clipboard"))
                                    .icon(IconName::ArrowUp)
                                    .on_click(move |_, _, cx| {
                                        export_view.update(cx, |this, cx| {
                                            this.export_industrial_simulator_profile(cx);
                                        });
                                    }),
                            )
                            .separator()
                            .item(
                                PopupMenuItem::new(tr("Delete"))
                                    .icon(IconName::Delete)
                                    .disabled(running || !can_delete)
                                    .on_click(move |_, window, cx| {
                                        delete_view.update(cx, |this, cx| {
                                            this.delete_industrial_simulator_profile(window, cx);
                                        });
                                    }),
                            )
                        }),
                    ),
            )
            .child(self.render_industrial_service_actions(mode, cx))
    }

    fn render_industrial_simulator_data_model(
        &self,
        mode: IndustrialMode,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let running = self.modbus_transport_locked(true);
        let cell_pending = self.local_services.industrial_points_table.read(cx).delegate().editing.is_some();
        let blocked = running || cell_pending;
        let details_open = self.local_services.industrial_points_table.read(cx).delegate().details_open;
        let rows = self
            .local_services
            .industrial_points
            .get(&mode)
            .map(Vec::as_slice)
            .unwrap_or_default();
        let device_count = rows
            .iter()
            .map(|point| point.device_id.as_str())
            .collect::<std::collections::BTreeSet<_>>()
            .len();
        let selected = self.local_services.selected_industrial_point.is_some();
        let has_selected_points = !self.local_services.selected_industrial_points.is_empty();
        let selected_point_count = self.local_services.selected_industrial_points.len();
        let point_table_view = cx.entity().clone();
        let import_point_table_view = point_table_view.clone();
        let export_csv_view = point_table_view.clone();
        let export_json_view = point_table_view.clone();
        let export_selected_csv_view = point_table_view.clone();
        let export_selected_json_view = point_table_view.clone();
        let export_template_csv_view = point_table_view.clone();
        let export_template_json_view = point_table_view.clone();

        v_flex()
            .size_full()
            .min_w_0()
            .min_h_0()
            .border_1()
            .border_color(cx.theme().border)
            .rounded(cx.theme().radius)
            .overflow_hidden()
            .child(
                self.render_section_header(
                    cx,
                    "Simulator Data Model",
                    h_flex()
                        .min_w_0()
                        .flex_wrap()
                        .justify_end()
                        .items_center()
                        .gap_1()
                        .child(
                            div()
                                .mr_2()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(tr("{points} points / {devices} devices / {selected} selected")
                                    .replace("{points}", &rows.len().to_string())
                                    .replace("{devices}", &device_count.to_string())
                                    .replace("{selected}", &selected_point_count.to_string())),
                        )
                        .children([
                            ("industrial-first-columns", IconName::ChevronLeft, "Show definition columns", 0),
                            ("industrial-last-columns", IconName::ChevronRight, "Show value and access columns", if mode.supports_simulation() { 7 } else { 5 }),
                        ].into_iter().map(|(id, icon, tooltip, column)| {
                            Button::new(id).xsmall().ghost().icon(icon).accessibility_label(tr(tooltip)).tooltip(tr(tooltip))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.local_services.industrial_points_table.update(cx, |table, cx| {
                                        let column = if column == 0 { 0 } else { table.delegate().last_column_index() };
                                        table.scroll_to_col(column, cx);
                                    });
                                }))
                        }))
                        .child(
                            Button::new(("industrial-definition-view", mode as usize))
                                .xsmall()
                                .label(tr("Definitions"))
                                .disabled(cell_pending)
                                .accessibility_label(tr("Show editable point definitions")).tooltip(tr("Show editable point definitions"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.set_industrial_table_view(industrial::table::IndustrialTableView::Definitions, cx);
                                })),
                        )
                        .child(
                            Button::new(("industrial-live-view", mode as usize))
                                .xsmall()
                                .label(tr("Live values"))
                                .disabled(cell_pending || !mode.supports_simulation())
                                .accessibility_label(tr("Show observed values and update outcomes")).tooltip(tr("Show observed values and update outcomes"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.set_industrial_table_view(industrial::table::IndustrialTableView::LiveValues, cx);
                                })),
                        )
                        .child(self.render_industrial_selected_actions(blocked, selected, has_selected_points, cx))
                        .child(
                            Button::new(("industrial-point-add", mode as usize))
                                .xsmall()
                                .ghost()
                                .icon(IconName::Plus)
                                .label(tr("Add"))
                                .disabled(blocked)
                                .accessibility_label(tr("Add a protocol data point")).tooltip(tr("Add a protocol data point"))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.add_industrial_simulator_point(window, cx);
                                })),
                        )
                        .child(
                            Button::new(("industrial-point-paste", mode as usize)).xsmall().ghost()
                                .label(tr("Paste rows")).disabled(blocked)
                                .accessibility_label(tr("Append inactive service definitions from CSV or TSV")).tooltip(tr("Append inactive service definitions from CSV or TSV"))
                                .on_click(cx.listener(|this, _, _, cx| this.paste_industrial_points(cx))),
                        )
                        .child(
                            Button::new(("industrial-point-reset", mode as usize))
                                .xsmall()
                                .ghost()
                                .icon(IconName::Redo2)
                                .label(tr("Reset"))
                                .disabled(blocked)
                                .accessibility_label(tr("Restore the built-in deterministic data model")).tooltip(tr("Restore the built-in deterministic data model"))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.reset_industrial_simulator_points(window, cx);
                                })),
                        )
                        .child(
                            Button::new(("industrial-point-menu", mode as usize))
                                .xsmall()
                                .ghost()
                                .icon(IconName::Ellipsis)
                                .accessibility_label(tr("Import or export point definitions")).tooltip(tr("Import or export point definitions"))
                                .dropdown_menu_with_anchor(
                                    Anchor::TopRight,
                                    workspace_menu(self.focus_handle.clone(), move |menu, _, _| {
                                        let import_point_table_view = import_point_table_view.clone();
                                        let export_csv_view = export_csv_view.clone();
                                        let export_json_view = export_json_view.clone();
                                        let export_selected_csv_view = export_selected_csv_view.clone();
                                        let export_selected_json_view = export_selected_json_view.clone();
                                        let export_template_csv_view = export_template_csv_view.clone();
                                        let export_template_json_view = export_template_json_view.clone();
                                        menu.item(
                                            PopupMenuItem::new(tr("Import point table"))
                                                .icon(IconName::ArrowDown)
                                                .disabled(blocked)
                                                .on_click(move |_, _, cx| {
                                                    import_point_table_view.update(cx, |this, cx| {
                                                        this.prompt_import_industrial_points(cx);
                                                    });
                                                }),
                                        )
                                        .separator()
                                        .item(
                                            PopupMenuItem::new(tr("Export point table as CSV"))
                                                .icon(IconName::ArrowUp)
                                                .disabled(blocked)
                                                .on_click(move |_, _, cx| {
                                                    export_csv_view.update(cx, |this, cx| {
                                                        this.prompt_export_industrial_points(
                                                            crate::gui::industrial::definition_exchange::PointTableFormat::Csv,
                                                            cx,
                                                        );
                                                    });
                                                }),
                                        )
                                        .item(
                                            PopupMenuItem::new(tr("Export point table as JSON"))
                                                .icon(IconName::ArrowUp)
                                                .disabled(blocked)
                                                .on_click(move |_, _, cx| {
                                                    export_json_view.update(cx, |this, cx| {
                                                        this.prompt_export_industrial_points(
                                                            crate::gui::industrial::definition_exchange::PointTableFormat::Json,
                                                            cx,
                                                        );
                                                    });
                                                }),
                                        )
                                        .separator()
                                        .item(
                                            PopupMenuItem::new(tr("Export selected points as CSV"))
                                                .icon(IconName::ArrowUp)
                                                .disabled(blocked || !has_selected_points)
                                                .on_click(move |_, _, cx| {
                                                    export_selected_csv_view.update(cx, |this, cx| {
                                                        this.prompt_export_selected_industrial_points(
                                                            crate::gui::industrial::definition_exchange::PointTableFormat::Csv,
                                                            cx,
                                                        );
                                                    });
                                                }),
                                        )
                                        .item(
                                            PopupMenuItem::new(tr("Export selected points as JSON"))
                                                .icon(IconName::ArrowUp)
                                                .disabled(blocked || !has_selected_points)
                                                .on_click(move |_, _, cx| {
                                                    export_selected_json_view.update(cx, |this, cx| {
                                                        this.prompt_export_selected_industrial_points(
                                                            crate::gui::industrial::definition_exchange::PointTableFormat::Json,
                                                            cx,
                                                        );
                                                    });
                                                }),
                                        )
                                        .separator()
                                        .item(
                                            PopupMenuItem::new(tr("Export protocol template as CSV"))
                                                .icon(IconName::ArrowDown)
                                                .disabled(blocked)
                                                .on_click(move |_, _, cx| {
                                                    export_template_csv_view.update(cx, |this, cx| {
                                                        this.prompt_export_industrial_point_template(
                                                            crate::gui::industrial::definition_exchange::PointTableFormat::Csv,
                                                            cx,
                                                        );
                                                    });
                                                }),
                                        )
                                        .item(
                                            PopupMenuItem::new(tr("Export protocol template as JSON"))
                                                .icon(IconName::ArrowDown)
                                                .disabled(blocked)
                                                .on_click(move |_, _, cx| {
                                                    export_template_json_view.update(cx, |this, cx| {
                                                        this.prompt_export_industrial_point_template(
                                                            crate::gui::industrial::definition_exchange::PointTableFormat::Json,
                                                            cx,
                                                        );
                                                    });
                                                }),
                                        )
                                    }),
                                ),
                        ),
                ),
            )
            .child(h_flex().items_center().justify_between().px_2().gap_2()
                .child(Label::new(tr("Edit cells in place. Enter or check applies; Escape cancels. Save persists definitions. Right-click for actions.")).text_xs().flex_1().min_w_0().whitespace_normal())
                .child(Button::new("service-point-details-toggle").xsmall().ghost()
                    .disabled(cell_pending)
                    .label(if details_open { tr("Hide advanced") } else { tr("Advanced") })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.local_services.industrial_points_table.update(cx, |table, cx| {
                            table.delegate_mut().details_open = !table.delegate().details_open; cx.notify();
                        }); cx.notify();
                    }))))
            .child(self.render_industrial_point_filter(cx))
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .items_start()
                    .child(
                        div()
                            .flex_1()
                            .h_full()
                            .min_w_0()
                            .min_h_0()
                            .overflow_hidden()
                            .child(
                                DataTable::new(&self.local_services.industrial_points_table)
                                    .bordered(false)
                                    .stripe(true),
                            ),
                    )
                    .when(details_open, |row| row.child(
                        v_flex()
                            .w(px(260.))
                            .min_w(px(240.))
                            .h_full()
                            .flex_none()
                            .min_h_0()
                            .p(PANEL_PADDING)
                            .gap(WORKSPACE_GAP)
                            .border_l_1()
                            .border_color(cx.theme().border)
                            .overflow_hidden()
                            .child(
                                h_flex()
                                    .w_full()
                                    .flex_shrink_0()
                                    .flex_wrap()
                                    .gap_1()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        Checkbox::new(("industrial-point-enabled", mode as usize))
                                            .label(tr("Enabled"))
                                            .checked(self.local_services.industrial_point_enabled)
                                            .disabled(blocked || !selected)
                                            .on_click(cx.listener(
                                                |this, checked: &bool, _, cx| {
                                                    this.toggle_industrial_simulator_point_enabled(
                                                        *checked, cx,
                                                    );
                                                },
                                            )),
                                    )
                                    .child(
                                        Button::new(("industrial-point-apply", mode as usize))
                                            .with_size(FORM_CONTROL_SIZE)
                                            .primary()
                                            .icon(IconName::Check)
                                            .label(tr("Apply"))
                                            .disabled(blocked || !selected)
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.apply_industrial_simulator_point(window, cx);
                                            })),
                                    )
                                    .child(
                                        Button::new(("industrial-point-discard", mode as usize))
                                            .with_size(FORM_CONTROL_SIZE)
                                            .label(tr("Discard"))
                                            .accessibility_label(tr("Reload the focused definition without saving or sending")).tooltip(tr("Reload the focused definition without saving or sending"))
                                            .disabled(blocked || !selected)
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                if let Some(index) = this.local_services.selected_industrial_point {
                                                    this.select_industrial_simulator_point(index, window, cx);
                                                }
                                            })),
                                    ),
                            )
                            .child(
                                div()
                                    .id("industrial-point-form")
                                    .flex_1()
                                    .min_h_0()
                                    .w_full()
                                    .overflow_y_scrollbar()
                                    .child(self.render_industrial_point_form(mode, running, blocked, selected, cx)),
                            )
                            .when(running, |this| {
                                this.child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(tr("Stop the simulator to edit its data model.")),
                                )
                            }),
                    )),
            )
    }

    fn render_industrial_point_form(
        &self,
        mode: IndustrialMode,
        running: bool,
        blocked: bool,
        selected: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        v_flex()
            .w_full()
            .flex_shrink_0()
            .gap(WORKSPACE_GAP)
            .child(self.render_box_title(cx, "Focused point"))
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(format!(
                        "Supported types: {}",
                        industrial_simulator_type_help(mode)
                    )),
            )
            .child(self.render_industrial_simulator_input(
                cx,
                "Device / unit",
                &self.local_services.industrial_point_device_input,
                blocked || !selected,
            ))
            .child(self.render_industrial_simulator_input(
                cx,
                "Name",
                &self.local_services.industrial_point_name_input,
                blocked || !selected,
            ))
            .child(self.render_industrial_simulator_input(
                cx,
                "Address / target",
                &self.local_services.industrial_point_target_input,
                blocked || !selected,
            ))
            .child(
                h_flex()
                    .w_full()
                    .items_start()
                    .gap_2()
                    .child(div().flex_1().min_w_0().child(
                        self.render_industrial_simulator_input(
                            cx,
                            "Data type",
                            &self.local_services.industrial_point_type_input,
                            blocked || !selected,
                        ),
                    ))
                    .child(
                        v_flex()
                            .w(px(125.))
                            .gap_1()
                            .child(self.render_box_title(cx, "Access"))
                            .child(
                                Select::new(
                                    &self
                                        .local_services
                                        .industrial_point_access_select,
                                )
                                .w_full()
                                .disabled(blocked || !selected || !capabilities::editable_access(mode)),
                            ),
                    ),
            )
            .child(self.render_industrial_simulator_input(
                cx,
                "Initial value",
                &self.local_services.industrial_point_value_input,
                blocked || !selected,
            ))
            .when(mode.supports_simulation(), |this| this.child(self.render_simulation_controls(running, selected, cx)))
    }

    fn render_industrial_service_actions(&self, mode: IndustrialMode, cx: &Context<Self>) -> impl IntoElement {
        let running = self.industrial.simulator.as_ref().is_some_and(|sim| sim.protocol == industrial_protocol_id(mode)
            || (mode == IndustrialMode::Modbus && sim.protocol == ProtocolId::ModbusRtu));
        let pending = self.industrial.service_pending;
        let cell_pending = self.local_services.industrial_points_table.read(cx).delegate().editing.is_some();
        let another_running = self.industrial.simulator.is_some() && !running;
        h_flex().gap(WORKSPACE_GAP).flex_shrink_0()
            .child(form_action(("industrial-simulator-toggle", mode as usize))
                .with_variant(if running { ButtonVariant::Secondary } else { ButtonVariant::Primary })
                .label(if pending { tr("Working...") } else if running { tr("Stop") } else { tr("Start") })
                .loading(pending).disabled(pending || another_running || (!running && cell_pending))
                .on_click(cx.listener(move |this, _, _, cx| this.toggle_industrial_local_service(mode, cx))))
            .child(Button::new(("industrial-copy-endpoint", mode as usize))
                .with_size(FORM_CONTROL_SIZE).ghost().icon(IconName::Copy).label(tr("Copy endpoint"))
                .disabled(!running).accessibility_label(tr("Copy the running service address for an external client")).tooltip(tr("Copy the running service address for an external client"))
                .on_click(cx.listener(|this, _, _, cx| this.copy_industrial_service_endpoint(cx))))
    }


    fn render_industrial_modbus(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        v_flex()
            .flex_1()
            .min_h_0()
            .gap(WORKSPACE_GAP)
            .child(self.render_modbus_connection_bar(window, cx))
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .items_start()
                    .gap(WORKSPACE_GAP)
                    .child(
                        self.render_point_workspace(
                            self.render_modbus_operation_panel(window, cx)
                                .into_any_element(),
                            window,
                            cx,
                        ),
                    ),
            )
            .child(self.render_industrial_log_panel(IndustrialOwner::Client, window, cx))
    }

    fn render_modbus_connection_bar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rtu = self.modbus_is_rtu(false);
        let is_busy = self.industrial.operation_pending;
        let connected = self.modbus_connected();
        let locked = self.modbus_transport_locked(false);
        let another_connected = self.industrial.connected && !connected;
        let controls = ui_layout::connection_row()
            .child(div().flex_shrink_0().child(self.render_modbus_transport_toggle(false, cx)))
            .when(rtu, |row| row
                .child(connection_field("Serial device", ConnectionWidth::text("/dev/cu.usbserial", 280.),
                    Input::new(&self.industrial.modbus_serial.device).with_size(FORM_CONTROL_SIZE).w_full().disabled(locked), window, cx))
                .children(self.modbus_serial_controls(false, window, cx)))
            .when(!rtu, |row| row
                .child(connection_field("Host", ConnectionWidth::text("192.168.100.100", 280.).accessory(),
                    Input::new(&self.industrial.host_input).with_size(FORM_CONTROL_SIZE).w_full().cleanable(true).disabled(locked), window, cx))
                .child(connection_field("Port", ConnectionWidth::text("65535", 88.),
                    Input::new(&self.industrial.port_input).with_size(FORM_CONTROL_SIZE).w_full().disabled(locked), window, cx)))
            .child(connection_field("Unit ID", ConnectionWidth::text("255", 72.),
                Input::new(&self.industrial.unit_id_input).with_size(FORM_CONTROL_SIZE).w_full().disabled(locked), window, cx))
            .child(connection_field("Timeout ms", ConnectionWidth::text("30000", 100.),
                Input::new(&self.industrial.timeout_input).with_size(FORM_CONTROL_SIZE).w_full().disabled(locked), window, cx))

            .child(connection_action("industrial-modbus-connect", window, cx)
                .with_variant(if connected { ButtonVariant::Secondary } else { ButtonVariant::Primary })
                .label(if is_busy { tr("Working...") } else if connected { tr("Disconnect") } else { tr("Connect") })
                .disabled(is_busy || another_connected)
                .on_click(cx.listener(|this, _, _, cx| this.toggle_industrial_connection(cx))));
        v_flex().w_full().min_w_0().flex_shrink_0().p(PANEL_PADDING).gap(WORKSPACE_GAP)
            .border_1().border_color(cx.theme().border).rounded(cx.theme().radius)
            .bg(cx.theme().secondary)
            .child(controls)
            .when(rtu, |panel| panel.child(self.modbus_serial_notice(false, cx)))
    }

    fn render_modbus_operation_panel(
        &self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let write_mode = self.industrial.operation_mode == IndustrialOperationMode::Write;
        let connected = self.modbus_connected();
        let last_result = self.industrial.last_result.clone();
        v_flex()
            .flex_1()
            .h_full()
            .min_w(px(420.))
            .min_h_0()
            .border_1()
            .border_color(cx.theme().border)
            .rounded(cx.theme().radius)
            .overflow_hidden()
            .child(
                self.workspace_tabs("industrial-operation-tabs", self.industrial.operation_mode as usize)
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
                "render_modbus_operation_panel-body",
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
                                    .gap(WORKSPACE_GAP)
                                    .items_end()
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w(px(180.))
                                            .gap_1()
                                            .child(self.render_box_title(cx, "Address space"))
                                            .child(
                                                Select::new(&self.industrial.area_select).w_full(),
                                            ),
                                    )
                                    .child(
                                        v_flex()
                                            .w(px(130.))
                                            .gap_1()
                                            .child(self.render_box_title(cx, "Address"))
                                            .child(Input::new(&self.industrial.address_input)),
                                    )
                                    .child(if write_mode {
                                        div().into_any_element()
                                    } else {
                                        v_flex()
                                            .w(px(130.))
                                            .gap_1()
                                            .child(self.render_box_title(cx, "Quantity"))
                                            .child(Input::new(&self.industrial.quantity_input))
                                            .into_any_element()
                                    })
                                    .child(
                                        Button::new(gpui_kit::ElementId::Name(
                                            format!(
                                                "industrial-execute-{}-{}",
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
                                                this.execute_industrial_operation(cx);
                                            }),
                                        ),
                                    ),
                            )
                            .when(write_mode, |this| {
                                this.child(
                                    v_flex()
                                        .gap_1()
                                        .child(self.render_box_title(
                                            cx,
                                            "Values (comma or whitespace separated; coils use 0/1)",
                                        ))
                                        .child(
                                            Input::new(&self.industrial.values_input)
                                                .cleanable(true)
                                                .w_full(),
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
                                            "industrial-latest-value",
                                            format!("```json\n{}\n```", last_result.value),
                                        )
                                        .scrollable(true)
                                        .selectable(true),
                                    )
                                    .into_any_element()
                            } else {
                                self.render_empty_state(
                                    cx,
                                    "No Modbus value yet",
                                    "Connect and execute a read or write operation.",
                                )
                                .into_any_element()
                            }),
                    ),
            ))
    }


    fn render_industrial_opcua(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        v_flex()
            .flex_1()
            .min_h_0()
            .gap(WORKSPACE_GAP)
            .child(self.render_opcua_connection_bar(window, cx))
            .child(
                self.workspace_tabs("opcua-workspace-mode", usize::from(self.industrial.monitor_visible))
                    .child(Tab::new().label(tr("Read / Write")))
                    .child(Tab::new().label(tr("Browse / Monitor")))
                    .on_click(cx.listener(|this, index: &usize, _, cx| {
                        let monitor_visible = *index == 1;
                        if this.industrial.monitor_visible == monitor_visible {
                            return;
                        }
                        if !this.ensure_point_cells_finished(cx) {
                            return;
                        }
                        if this.industrial.operation_pending {
                            this.set_local_error_message("Wait for the pending client operation before switching views", cx);
                            return;
                        }
                        this.industrial.monitor_visible = monitor_visible;
                        cx.notify();
                    })),
            )
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .items_start()
                    .gap(WORKSPACE_GAP)
                    .child(if self.industrial.monitor_visible {
                        div()
                            .size_full()
                            .child(self.industrial.monitor.clone())
                            .into_any_element()
                    } else {
                        self.render_opcua_operation_panel(window, cx)
                            .into_any_element()
                    }),
            )
            .child(self.render_industrial_log_panel(IndustrialOwner::Client, window, cx))
    }

    fn render_opcua_connection_bar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_busy = self.industrial.operation_pending;
        let connected = self.industrial.connected_protocol == Some(ProtocolId::OpcUa);
        let another_connected = self.industrial.connected && !connected;
        v_flex().w_full().min_w_0().flex_shrink_0().p(PANEL_PADDING)
            .border_1().border_color(cx.theme().border).rounded(cx.theme().radius)
            .bg(cx.theme().secondary)
            .child(ui_layout::connection_row()
                    .child(connection_field("Host", ConnectionWidth::text("192.168.100.100", 240.).accessory(),
                        Input::new(&self.industrial.opcua_host_input).with_size(FORM_CONTROL_SIZE).w_full().cleanable(true).disabled(connected), window, cx))
                    .child(connection_field("Port", ConnectionWidth::text("65535", 88.),
                        Input::new(&self.industrial.opcua_port_input).with_size(FORM_CONTROL_SIZE).w_full().disabled(connected), window, cx))
                    .child(connection_field("Endpoint path", ConnectionWidth::text("/UA/Server", 180.),
                        Input::new(&self.industrial.opcua_path_input).with_size(FORM_CONTROL_SIZE).w_full().disabled(connected), window, cx))
                    .child(connection_field("Timeout ms", ConnectionWidth::text("30000", 100.),
                        Input::new(self.industrial.client_timeout(IndustrialMode::OpcUa)).with_size(FORM_CONTROL_SIZE).w_full().disabled(connected), window, cx))
                    .child(connection_field("Username (optional)", ConnectionWidth::text("Anonymous", 160.),
                        Input::new(&self.industrial.opcua_username_input).with_size(FORM_CONTROL_SIZE).w_full().disabled(connected), window, cx))
                    .child(connection_field("Password (session)", ConnectionWidth::text("Password", 160.).accessory(),
                        Input::new(&self.industrial.opcua_password_input).with_size(FORM_CONTROL_SIZE).w_full().disabled(connected), window, cx))
                    .child(form_action("opcua-security").label(tr("Security"))
                        .disabled(connected || is_busy).on_click(cx.listener(|this, _, window, cx| this.open_opcua_security(window, cx))))

                    .child(connection_action(gpui_kit::ElementId::Name(format!("opcua-connect-{connected}-{is_busy}").into()), window, cx)
                        .with_variant(if connected { ButtonVariant::Secondary } else { ButtonVariant::Primary })
                        .label(if is_busy { tr("Working...") } else if connected { tr("Disconnect") } else { tr("Connect") })
                        .accessibility_label(if connected { "Disconnect from the OPC UA endpoint" } else { "Connect to the configured OPC UA endpoint" })
                        .tooltip(if connected { "Disconnect from the OPC UA endpoint" } else { "Connect to the configured OPC UA endpoint" })
                        .disabled(is_busy || another_connected)
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_opcua_connection(cx)))))
    }


    fn render_opcua_operation_panel(
        &self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let write_mode = self.industrial.operation_mode == IndustrialOperationMode::Write;
        let connected = self.industrial.connected_protocol == Some(ProtocolId::OpcUa);
        let last_result = self.industrial.last_result.clone();
        v_flex()
            .flex_1()
            .h_full()
            .min_w(px(420.))
            .min_h_0()
            .border_1()
            .border_color(cx.theme().border)
            .rounded(cx.theme().radius)
            .overflow_hidden()
            .child(
                self.workspace_tabs("opcua-operation-tabs", self.industrial.operation_mode as usize)
                    .on_click(cx.listener(|this, index: &usize, _, cx| {
                        this.set_industrial_operation_mode(
                            IndustrialOperationMode::from_index(*index),
                            cx,
                        );
                    }))
                    .child(Tab::new().label(tr("Read")))
                    .child(Tab::new().label(tr("Write"))),
            )
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .flex_wrap()
                    .gap_2()
                    .p_2()
                    .flex_shrink_0()
                    .children(
                        [
                            (
                                "opcua-endpoints",
                                "Endpoints",
                                rustman_iot_api::OperationKind::Discover,
                                true,
                                false,
                            ),
                            (
                                "opcua-browse",
                                "Browse",
                                rustman_iot_api::OperationKind::Discover,
                                false,
                                false,
                            ),
                            (
                                "opcua-subscribe",
                                "Subscribe",
                                rustman_iot_api::OperationKind::Subscribe,
                                false,
                                false,
                            ),
                            (
                                "opcua-updates",
                                "Latest values",
                                rustman_iot_api::OperationKind::Read,
                                false,
                                true,
                            ),
                            (
                                "opcua-unsubscribe",
                                "Unsubscribe",
                                rustman_iot_api::OperationKind::Unsubscribe,
                                false,
                                false,
                            ),
                        ]
                        .into_iter()
                        .map(
                            |(id, label, operation, endpoints, subscription)| {
                                Button::new(id)
                                    .small()
                                    .label(tr(label))
                                    .disabled(!connected || self.industrial.operation_pending)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.inspect_opcua(
                                            operation.clone(),
                                            endpoints,
                                            subscription,
                                            cx,
                                        )
                                    }))
                            },
                        ),
                    ),
            )
            .child(fill_scroll_viewport(
                "render_opcua_operation_panel-body",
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
                                            .min_w(px(220.))
                                            .gap_1()
                                            .child(self.render_box_title(cx, "Node ID"))
                                            .child(
                                                Input::new(&self.industrial.opcua_node_input)
                                                    .cleanable(true),
                                            ),
                                    )
                                    .when(write_mode, |this| {
                                        this.child(
                                            v_flex()
                                                .w(px(150.))
                                                .gap_1()
                                                .child(self.render_box_title(cx, "Data type"))
                                                .child(
                                                    Select::new(
                                                        &self.industrial.opcua_data_type_select,
                                                    )
                                                    .w_full(),
                                                ),
                                        )
                                    })
                                    .child(
                                        Button::new(gpui_kit::ElementId::Name(
                                            format!(
                                                "opcua-execute-{}-{}",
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
                                                this.execute_opcua_operation(cx);
                                            }),
                                        ),
                                    ),
                            )
                            .when(write_mode, |this| {
                                this.child(
                                    v_flex()
                                        .gap_1()
                                        .child(self.render_box_title(
                                            cx,
                                            "Value (ByteString accepts comma-separated bytes)",
                                        ))
                                        .child(
                                            Input::new(&self.industrial.opcua_value_input)
                                                .cleanable(true)
                                                .w_full(),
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
                                            "opcua-latest-value",
                                            format!("```json\n{}\n```", last_result.value),
                                        )
                                        .scrollable(true)
                                        .selectable(true),
                                    )
                                    .into_any_element()
                            } else {
                                self.render_empty_state(
                                    cx,
                                    "No OPC UA value yet",
                                    "Connect and read or write a node value.",
                                )
                                .into_any_element()
                            }),
                    ),
            ))
    }


    #[track_caller]
    fn render_industrial_simulator_input(
        &self,
        cx: &Context<Self>,
        label: &str,
        input: &Entity<InputState>,
        disabled: bool,
    ) -> impl IntoElement {
        v_flex()
            .gap_1()
            .child(self.render_box_title(cx, label))
            .child(Input::new(input).w_full().disabled(disabled))
    }

    pub(super) fn render_industrial_log_panel(
        &self,
        owner: IndustrialOwner,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        v_flex()
            .h(super::ui_layout::industrial_monitor_log_height(
                window.viewport_size().height, self.industrial.monitor_log_expanded[owner.index()]))
            .flex_shrink_0()
            .min_h_0()
            .border_1()
            .border_color(cx.theme().border)
            .rounded(cx.theme().radius)
            .overflow_hidden()
            .child(
                self.render_section_header(
                    cx,
                    &format!("{} ({})", tr(owner.label()), self.industrial.logs[owner.index()].len()),
                    h_flex()
                        .gap_1()
                        .map(|row| {
                            row.child(
                                Button::new("industrial-monitor-log-toggle")
                                    .xsmall()
                                    .ghost()
                                    .icon(if self.industrial.monitor_log_expanded[owner.index()] {
                                        IconName::ChevronDown
                                    } else {
                                        IconName::ChevronRight
                                    })
                                    .accessibility_label(tr("Expand or collapse protocol log")).tooltip(tr("Expand or collapse protocol log"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.industrial.monitor_log_expanded[owner.index()] =
                                            !this.industrial.monitor_log_expanded[owner.index()];
                                        cx.notify();
                                    })),
                            )
                        })
                        .child(
                            Button::new("industrial-log-top")
                                .xsmall()
                                .ghost()
                                .icon(Icon::new(IconName::ChevronUp).size(px(13.)))
                                .accessibility_label(tr("Scroll to first event")).tooltip(tr("Scroll to first event"))
                                .disabled(self.industrial.logs[owner.index()].is_empty())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.industrial.log_scroll[owner.index()].scroll_to_top_of_item(0);
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("industrial-log-bottom")
                                .xsmall()
                                .ghost()
                                .icon(Icon::new(IconName::ChevronDown).size(px(13.)))
                                .accessibility_label(tr("Scroll to latest event")).tooltip(tr("Scroll to latest event"))
                                .disabled(self.industrial.logs[owner.index()].is_empty())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.industrial.log_scroll[owner.index()].scroll_to_bottom();
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("industrial-log-clear")
                                .xsmall()
                                .ghost()
                                .icon(Icon::new(IconName::Delete).size(px(13.)))
                                .accessibility_label(tr("Clear protocol log")).tooltip(tr("Clear protocol log"))
                                .disabled(self.industrial.logs[owner.index()].is_empty())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.clear_industrial_logs(owner, cx);
                                })),
                        ),
                ),
            )
            .when(self.industrial.monitor_log_expanded[owner.index()], |panel| panel.child(
                v_flex()
                    .id(("industrial-log-scroll", owner.index()))
                    .flex_1()
                    .min_h_0()
                    .relative()
                    .track_scroll(&self.industrial.log_scroll[owner.index()])
                    .overflow_y_scroll()
                    .vertical_scrollbar(&self.industrial.log_scroll[owner.index()])
                    .when(self.industrial.logs[owner.index()].is_empty(), |this| {
                        this.child(self.render_empty_state(
                            cx,
                            owner.label(),
                            match owner { IndustrialOwner::Client => "Connect to a device to see client diagnostics.", IndustrialOwner::Service => "Start a service to inspect supported traffic events from external clients." },
                        ))
                    })
                    .children(
                        self.industrial
                            .logs[owner.index()]
                            .iter()
                            .enumerate()
                            .map(|(index, entry)| {
                                let detail = entry.detail.as_ref().map(|detail| {
                                    div().mt_2().h(px(96.)).min_h(px(72.)).child(
                                        TextView::markdown(
                                            gpui_kit::ElementId::Name(
                                                format!("industrial-log-detail-{index}").into(),
                                            ),
                                            format!("```text\n{detail}\n```"),
                                        )
                                        .scrollable(true)
                                        .selectable(true),
                                    )
                                });
                                ListItem::new(gpui_kit::ElementId::Name(
                                    format!("industrial-log-{index}").into(),
                                ))
                                .flex_shrink_0()
                                .accessibility_label(format!("{} {} {}", entry.time, entry.source, entry.message))
                                .px_3()
                                .py_2()
                                .child(
                                    v_flex()
                                        .w_full()
                                        .min_w_0()
                                        .child(
                                            h_flex()
                                                .w_full()
                                                .gap(WORKSPACE_GAP)
                                                .child(
                                                    div()
                                                        .w(px(64.))
                                                        .text_xs()
                                                        .text_color(cx.theme().muted_foreground)
                                                        .child(entry.time.clone()),
                                                )
                                                .child(
                                                    div()
                                                        .w(px(82.))
                                                        .text_xs()
                                                        .font_medium()
                                                        .child(entry.source.clone()),
                                                )
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .text_sm()
                                                        .child(entry.message.clone()),
                                                ),
                                        )
                                        .when_some(detail, |this, detail| this.child(detail)),
                                )
                                .into_any_element()
                            }),
                    ),
            ))
    }
}
