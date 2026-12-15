use super::*;
use gpui_kit::component::{
    button::ButtonGroup, input::Input, label::Label, table::DataTable, Disableable,
};
impl SnmpSenderView {
    fn field(
        &self,
        key: &'static str,
        label: &'static str,
        width: ConnectionWidth,
        locked: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        connection_field(
            label,
            width,
            Input::new(&self.fields[key])
                .aria_label(label)
                .with_size(FORM_CONTROL_SIZE)
                .w_full()
                .disabled(locked),
            window,
            cx,
        )
    }
}
impl Render for SnmpSenderView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pending = self.pending.is_some();
        let locked = pending || self.editing(cx);
        let connection=ui_layout::connection_row()
            .child(self.field("host","Receiver host",ConnectionWidth::text("127.0.0.1", 280.),locked,window,cx))
            .child(self.field("port","Port",ConnectionWidth::text("65535", 92.),locked,window,cx))
            .child(self.field("community","Community (not saved)",ConnectionWidth::text("community", 220.),locked,window,cx))
            .child(self.field("timeout","Timeout ms",ConnectionWidth::text("30000", 110.),locked,window,cx))
            .child(ui_layout::stateful_action("snmp-notification-send",["Send once","Cancel"],window,cx).primary()
                .label(if pending {tr("Cancel")} else {tr("Send once")}).disabled(!pending&&locked)
                .on_click(cx.listener(|this,_,_,cx|this.send(cx))))
            .child(ui_layout::form_action("snmp-notification-save").label(tr("Save")).disabled(locked)
                .tooltip("Save the notification definition, excluding credentials and last outcome; never sends")
                .on_click(cx.listener(|this,_,_,cx|{match this.capture(cx){Ok(draft)=>{this.draft=draft;cx.emit(Save);},Err(error)=>this.message=error}cx.notify();})));
        let modes = ButtonGroup::new("snmp-notification-kind")
            .with_size(FORM_CONTROL_SIZE)
            .compact()
            .outline()
            .disabled(locked)
            .child(
                Button::new("trap")
                    .label("Trap")
                    .selected(self.draft.kind == SnmpNotificationKind::Trap),
            )
            .child(
                Button::new("inform")
                    .label("Inform")
                    .selected(self.draft.kind == SnmpNotificationKind::Inform),
            )
            .on_click(cx.listener(|this, indices: &Vec<usize>, _, cx| {
                if let Some(index) = indices.last() {
                    this.draft.kind = if *index == 0 {
                        SnmpNotificationKind::Trap
                    } else {
                        SnmpNotificationKind::Inform
                    };
                    cx.notify();
                }
            }));
        v_flex().size_full().min_w_0().min_h_0().gap(WORKSPACE_GAP)
            .child(connection)
            .child(ui_layout::connection_row().child(modes)
                .child(self.field("oid","Notification OID",ConnectionWidth::text("1.3.6.1.6.3.1.1.5.1", 360.),locked,window,cx))
                .child(self.field("uptime","Uptime ticks (1/100 s)",ConnectionWidth::text("4294967295", 210.),locked,window,cx))
                .child(ui_layout::form_action("snmp-notification-add").icon(IconName::Plus).label(tr("Add binding")).disabled(locked||self.draft.bindings.len()>=16)
                    .on_click(cx.listener(|this,_,_,cx|this.add(cx)))))
            .child(Label::new("Experimental v2c / UDP, plaintext. At most 16 additional bindings and a 4 KiB send command. No retries, automatic notifications or v3 fallback.").text_xs().whitespace_normal())
            .child(Label::new(self.message.clone()).text_sm().whitespace_normal())
            .child(div().flex_1().min_w_0().min_h_0().overflow_hidden().child(DataTable::new(&self.table)))
    }
}
