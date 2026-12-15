use super::*;
use gpui_kit::component::{
    checkbox::Checkbox, input::Input, label::Label, table::DataTable, Disableable,
};
impl Render for SnmpReceiverView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let busy = self.pending.is_some() && !self.refreshing;
        let locked = self.active.is_some() || busy;
        let mut connection = ui_layout::connection_row();
        for (key, label, max) in [
            ("bind", "Bind address", 200.),
            ("sources", "Allowed source IPs", 400.),
            ("community", "Community (not saved)", 220.),
        ] {
            connection = connection.child(connection_field(
                label,
                ConnectionWidth::text(
                    if key == "sources" {
                        "127.0.0.1, ::1"
                    } else {
                        "127.0.0.1:1162"
                    },
                    max,
                ),
                Input::new(&self.fields[key])
                    .aria_label(label)
                    .with_size(FORM_CONTROL_SIZE)
                    .w_full()
                    .disabled(locked),
                window,
                cx,
            ));
        }
        connection=connection
            .child(ui_layout::stateful_action("snmp-receiver-toggle",["Start","Stop","Cancel"],window,cx).primary()
                .label(if busy {tr("Cancel")} else if locked {tr("Stop")} else {tr("Start")}).on_click(cx.listener(|this,_,_,cx|this.toggle(cx))))
            .child(ui_layout::form_action("snmp-receiver-save").label(tr("Save")).disabled(busy)
                .tooltip("Save bind and source admission only; credentials and listening state are excluded")
                .on_click(cx.listener(|this,_,_,cx|{match this.capture(cx) {Ok(definition)=>{this.definition=definition;cx.emit(ViewEvent::Save);},Err(error)=>this.message=error}cx.notify();})))
            .child(ui_layout::form_action("snmp-receiver-copy").icon(IconName::Copy).label(tr("Copy events")).disabled(self.snapshot.is_none())
                .on_click(cx.listener(|this,_,_,cx|{if let Some(snapshot)=&this.snapshot {if let Ok(json)=serde_json::to_string_pretty(snapshot) {cx.write_to_clipboard(ClipboardItem::new_string(json));}}})));
        v_flex().size_full().min_w_0().min_h_0().gap(WORKSPACE_GAP)
            .child(connection)
            .child(h_flex().items_center().flex_wrap().gap_2()
                .child(Checkbox::new("snmp-receiver-network").label(tr("Allow non-loopback bind")).checked(self.allow_network).disabled(locked)
                    .on_click(cx.listener(|this,checked,_,cx|{this.allow_network = *checked;cx.notify();})))
                .child(Label::new("Experimental v2c / UDP, plaintext. 128 events / 256 KiB retained; 8 KiB datagrams. No v3 or durable-delivery claim.").text_xs().whitespace_normal()))
            .child(Label::new(self.message.clone()).text_sm().whitespace_normal())
            .child(div().flex_1().min_w_0().min_h_0().overflow_hidden().child(DataTable::new(&self.table)))
    }
}
