use super::*;
use gpui_kit::component::{
    checkbox::Checkbox, input::Input, label::Label, table::DataTable, Disableable,
};

impl Render for SnmpServiceView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let busy = self.pending.is_some();
        let editing = self.editing(cx);
        let locked = self.active.is_some() || busy;
        let fields = [
            ("bind", "Bind address", 200.),
            ("subtree", "Read subtree", 300.),
            ("community", "Community (not saved)", 230.),
        ];
        let mut connection = ui_layout::connection_row();
        for (key, label, max) in fields {
            connection = connection.child(connection_field(
                label,
                ConnectionWidth::text(
                    if key == "subtree" {
                        "1.3.6.1.4.1"
                    } else {
                        "127.0.0.1:1161"
                    },
                    max,
                ),
                Input::new(&self.fields[key])
                    .aria_label(label)
                    .with_size(FORM_CONTROL_SIZE)
                    .w_full()
                    .disabled(locked || editing),
                window,
                cx,
            ));
        }
        connection=connection
            .child(ui_layout::stateful_action("snmp-agent-toggle",["Start","Stop","Cancel"],window,cx).primary()
                .label(if busy {tr("Cancel")} else if locked {tr("Stop")} else {tr("Start")}).disabled(editing)
                .on_click(cx.listener(|this,_,_,cx|this.toggle(cx))))
            .child(ui_layout::form_action("snmp-agent-save").label(tr("Save")).disabled(busy||editing)
                .tooltip("Save inactive definitions and seed values only; community and network acknowledgement are not saved")
                .on_click(cx.listener(|this,_,_,cx|{
                    match this.capture(cx) {Ok(definition)=>{this.definition=definition;this.message="Save requested; runtime values and credentials excluded.".into();cx.emit(Save);},Err(error)=>this.message=error}
                    cx.notify();
                })))
            .child(ui_layout::form_action("snmp-agent-add").icon(IconName::Plus).label(tr("Add point")).disabled(locked||editing)
                .on_click(cx.listener(|this,_,_,cx|this.add(cx))));
        v_flex().flex_1().size_full().min_w_0().min_h_0().gap(WORKSPACE_GAP)
            .child(connection)
            .child(h_flex().gap_2().items_center().flex_wrap()
                .child(Checkbox::new("snmp-agent-network").label(tr("Allow non-loopback bind")).checked(self.allow_network).disabled(locked)
                    .on_click(cx.listener(|this,checked,_,cx|{this.allow_network = *checked;cx.notify();})))
                .child(Label::new("Experimental v2c / UDP. Plaintext. Remote reads only; v3, SET and notifications unavailable here.").text_xs().whitespace_normal()))
            .child(Label::new(self.message.clone()).text_sm().whitespace_normal())
            .child(div().flex_1().min_w_0().min_h_0().overflow_hidden().child(DataTable::new(&self.table)))
    }
}
