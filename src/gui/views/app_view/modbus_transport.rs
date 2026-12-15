//! Shared inline transport controls for the Modbus client and local service.
mod fields;
pub(super) use fields::ModbusTransportFields;

use super::*;
use crate::gui::session::modbus::{transport_edit_locked, ModbusTransport};
use gpui_kit::component::{
    button::ButtonGroup, input::Input, label::Label, select::Select, Disableable,
};
use rustman_iot_api::{ProtocolId, SerialSettings};

impl RustmanAppView {
    pub(super) fn modbus_client_settings(
        &self,
        cx: &App,
    ) -> std::collections::BTreeMap<String, String> {
        let mut settings = self.industrial.modbus_serial.capture(cx).settings();
        for (key, input) in [
            ("tcp_host", &self.industrial.host_input),
            ("tcp_port", &self.industrial.port_input),
            ("unit_id", &self.industrial.unit_id_input),
            ("timeout_ms", &self.industrial.timeout_input),
        ] {
            settings.insert(key.into(), input.read(cx).value().to_string());
        }
        settings
    }

    pub(super) fn modbus_connected(&self) -> bool {
        matches!(
            self.industrial.connected_protocol,
            Some(ProtocolId::ModbusTcp | ProtocolId::ModbusRtu)
        )
    }

    fn modbus_fields(&self, server: bool) -> &ModbusTransportFields {
        if server {
            &self.industrial.modbus_server_serial
        } else {
            &self.industrial.modbus_serial
        }
    }

    pub(super) fn modbus_transport_locked(&self, server: bool) -> bool {
        transport_edit_locked(
            if server { self.industrial.service_pending } else { self.industrial.operation_pending },
            if server {
                self.industrial.simulator.is_some()
            } else {
                self.industrial.connected
            },
        )
    }

    pub(super) fn modbus_is_rtu(&self, server: bool) -> bool {
        self.modbus_fields(server).transport == ModbusTransport::Rtu
    }

    pub(super) fn modbus_serial_settings(
        &self,
        server: bool,
        cx: &App,
    ) -> Result<Option<SerialSettings>, String> {
        self.modbus_fields(server).capture(cx).serial_settings()
    }

    pub(super) fn set_modbus_transport(&mut self, server: bool, transport: ModbusTransport, cx: &mut Context<Self>) {
        if !server {
            if self.modbus_fields(false).transport != transport {
                self.request_point_navigation(super::point_lists::PointNavigation::Transport(transport), cx);
            }
        } else { self.set_modbus_transport_now(server, transport, cx); }
    }

    pub(super) fn set_modbus_transport_now(
        &mut self,
        server: bool,
        transport: ModbusTransport,
        cx: &mut Context<Self>,
    ) {
        if self.modbus_transport_locked(server) {
            self.set_local_error_message("Stop or disconnect before changing transport", cx);
            return;
        }
        let fields = if server {
            &mut self.industrial.modbus_server_serial
        } else {
            &mut self.industrial.modbus_serial
        };
        fields.transport = transport;
        if server { self.schedule_gui_session_save(cx); }
        cx.notify();
    }

    pub(super) fn render_modbus_transport_toggle(
        &self,
        server: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let rtu = self.modbus_is_rtu(server);
        let locked = self.modbus_transport_locked(server);
        let prefix = if server {
            "modbus-server"
        } else {
            "modbus-client"
        };
        ButtonGroup::new((prefix, 0usize))
            .with_size(FORM_CONTROL_SIZE)
            .compact()
            .outline()
            .disabled(locked)
            .child(
                Button::new((prefix, 1usize))
                    .label("TCP")
                    .selected(!rtu)
                    .tooltip(if locked {
                        "Stop or disconnect before changing transport"
                    } else {
                        "Configure Modbus TCP"
                    }),
            )
            .child(
                Button::new((prefix, 2usize))
                    .label("RTU")
                    .selected(rtu)
                    .tooltip(if locked {
                        "Stop or disconnect before changing transport"
                    } else {
                        "Configure Modbus RTU"
                    }),
            )
            .on_click(cx.listener(move |this, selected: &Vec<usize>, _, cx| {
                if let Some(index) = selected.last() {
                    this.set_modbus_transport(
                        server,
                        if *index == 1 {
                            ModbusTransport::Rtu
                        } else {
                            ModbusTransport::Tcp
                        },
                        cx,
                    );
                }
            }))
    }

    pub(super) fn modbus_serial_controls(&self, server: bool, window: &Window, cx: &App) -> Vec<Div> {
        let fields = self.modbus_fields(server);
        let locked = self.modbus_transport_locked(server);
        vec![
            connection_field("Device mode", ConnectionWidth::text("Native device", 150.).accessory(),
                Select::new(&fields.mode).with_size(FORM_CONTROL_SIZE).w_full().disabled(locked), window, cx),
            connection_field("Baud rate", ConnectionWidth::text("115200", 96.),
                Input::new(&fields.baud).with_size(FORM_CONTROL_SIZE).w_full().disabled(locked), window, cx),
            connection_field("Parity", ConnectionWidth::text("None", 88.).accessory(),
                Select::new(&fields.parity).with_size(FORM_CONTROL_SIZE).w_full().disabled(locked), window, cx),
            connection_field("Stop bits", ConnectionWidth::text("2", 72.).accessory(),
                Select::new(&fields.stop).with_size(FORM_CONTROL_SIZE).w_full().disabled(locked), window, cx),
        ]
    }

    pub(super) fn modbus_serial_notice(&self, server: bool, cx: &App) -> impl IntoElement {
        Label::new(if self.modbus_fields(server).is_virtual(cx) {
            "Virtual PTY requires 8/N/1 without flow control. Baud is not a physical clock. Client and service need opposite endpoints."
        } else {
            "8 data bits, no flow control, exclusive device ownership. Client and service need opposite endpoints. Broadcast and RS-485 direction control are not supported."
        }).text_xs().text_color(cx.theme().muted_foreground).whitespace_normal()
    }

}
