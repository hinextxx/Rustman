use super::*;
use gpui_kit::component::Sizable;
impl SerialWorkspace {
    pub(super) fn load_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((name, d)) = self.pending_input.take() else {
            return;
        };
        for (input, value) in [
            (&self.name, name),
            (&self.device, d.port.device),
            (&self.baud, d.port.baud_rate.to_string()),
            (&self.timeout, d.timeout_ms.to_string()),
        ] {
            input.update(cx, |state, cx| state.set_value(value, window, cx));
        }
        self.payload
            .update(cx, |state, cx| state.set_value(d.payload, window, cx));
        for (input, index) in [
            (&self.bits, usize::from(d.port.data_bits.saturating_sub(5))),
            (&self.stop, usize::from(d.port.stop_bits.saturating_sub(1))),
            (
                &self.parity,
                match d.port.parity {
                    Parity::None => 0,
                    Parity::Even => 1,
                    Parity::Odd => 2,
                },
            ),
            (
                &self.flow,
                match d.port.flow_control {
                    FlowControl::None => 0,
                    FlowControl::Software => 1,
                    FlowControl::Hardware => 2,
                },
            ),
            (&self.mode, usize::from(d.port.virtual_port)),
            (
                &self.encoding,
                usize::from(d.encoding == SocketEncoding::Hex),
            ),
        ] {
            input.update(cx, |state, cx| {
                state.set_selected_index(Some(IndexPath::default().row(index)), window, cx)
            });
        }
    }
}
impl Render for SerialWorkspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.load_inputs(window, cx);
        let connected = self.state != ConnectionState::Disconnected;
        let busy = self.pending.is_some();
        v_flex().size_full().min_w_0().min_h_0().gap_2()
            .child(ui_layout::connection_row()
                .child(connection_field("Serial device", ConnectionWidth::text("/dev/cu.usbserial", 280.),
                    Input::new(&self.device).with_size(FORM_CONTROL_SIZE).w_full().disabled(connected), window, cx))
                .child(connection_field("Device mode", ConnectionWidth::text("Native device", 150.).accessory(),
                    Select::new(&self.mode).with_size(FORM_CONTROL_SIZE).w_full().disabled(connected), window, cx))
                .child(connection_field("Baud rate", ConnectionWidth::text("115200", 96.),
                    Input::new(&self.baud).with_size(FORM_CONTROL_SIZE).w_full().disabled(connected), window, cx))
                .child(connection_field("Data bits", ConnectionWidth::text("8", 72.).accessory(),
                    Select::new(&self.bits).with_size(FORM_CONTROL_SIZE).w_full().disabled(connected), window, cx))
                .child(connection_field("Parity", ConnectionWidth::text("None", 88.).accessory(),
                    Select::new(&self.parity).with_size(FORM_CONTROL_SIZE).w_full().disabled(connected), window, cx))
                .child(connection_field("Stop bits", ConnectionWidth::text("2", 72.).accessory(),
                    Select::new(&self.stop).with_size(FORM_CONTROL_SIZE).w_full().disabled(connected), window, cx))
                .child(connection_field("Flow control", ConnectionWidth::text("Hardware", 116.).accessory(),
                    Select::new(&self.flow).with_size(FORM_CONTROL_SIZE).w_full().disabled(connected), window, cx))
                .child(connection_field("Send timeout (ms)", ConnectionWidth::text("30000", 120.),
                    Input::new(&self.timeout).with_size(FORM_CONTROL_SIZE).w_full().disabled(connected), window, cx))
                .child(form_action("serial-save").label(tr("Save")).disabled(self.saving).on_click(cx.listener(|this,_,_,cx| this.save(cx))))
                .child(connection_action("serial-connect", window, cx).primary()
                    .label(match self.state { ConnectionState::Disconnected=>"Connect", ConnectionState::Connecting=>"Cancel", ConnectionState::Disconnecting=>"Closing...", _=>"Disconnect" })
                    .disabled(self.state==ConnectionState::Disconnecting).on_click(cx.listener(|this,_,_,cx| this.toggle(cx)))))
            .child(div().text_xs().text_color(cx.theme().muted_foreground).child("Virtual PTY: use 8/N/1 without flow control; baud is not a physical clock. RX entries are fragments. Text is lossy UTF-8; Hex preserves bytes."))
            .child(v_flex().flex_1().min_h_0().min_w_0().gap_2()
                .child(h_flex().min_w_0().flex_wrap().items_center().gap_2().flex_shrink_0()
                    .child(div().flex_1().flex_shrink_0().child(tr("Payload (up to 64 KiB)")))
                    .child(super::super::realtime::payload_authoring::socket_message_status(
                        self.encoding(cx), &self.payload.read(cx).value(), 64 * 1024, false))
                    .child(form_action("serial-stream-tools").label(self.stream_tools.read(cx).label()).on_click({
                        let tools = self.stream_tools.clone(); move |_, window, cx| super::super::stream_tools::open(tools.clone(), window, cx)
                    }))
                    .child(ui_layout::fixed_form_control(px(110.)).child(Select::new(&self.encoding).with_size(FORM_CONTROL_SIZE).w_full()))
                    .child(ui_layout::stateful_action("serial-send", ["Send", "Cancel send"], window, cx).primary().label(if busy { tr("Cancel send") } else { tr("Send") }).disabled(self.state!=ConnectionState::Connected).on_click(cx.listener(|this,_,_,cx| this.send(cx)))))
                .child(div().flex_1().min_h_0().overflow_hidden().child(Editor::new(&self.payload).size_full())))
            .child(ui_layout::status_strip(cx)
                .child(div().flex_1().min_w_0().child(self.status.clone()))
                .child(div().flex_shrink_0().child(format!("TX {} B / RX {} B",self.tx_bytes,self.rx_bytes))))
            .child(self.render_traffic(cx))
    }
}
