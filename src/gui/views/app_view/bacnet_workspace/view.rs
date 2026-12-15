use super::*;
impl BacnetWorkspaceView {
    fn input(&self, key: &str, label: &str, width: f32, disabled: bool) -> AnyElement {
        v_flex()
            .gap_1()
            .w(px(width))
            .child(label.to_string())
            .child(Input::new(&self.fields[key]).small().disabled(disabled))
            .into_any_element()
    }
}
impl Render for BacnetWorkspaceView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let busy = self.pending.is_some();
        let inactive = busy || !self.connected;
        let tabs = super::super::ui_layout::workspace_tabs("bacnet-workspace-tabs")
            .selected_index(self.tab)
            .children([
                Tab::new().label(tr("Devices & Objects")),
                Tab::new().label(tr("Property List")),
                Tab::new().label("COV"),
            ])
            .on_click(cx.listener(|this, index: &usize, _, cx| {
                this.tab = *index;
                this.polling = false;
                this.refresh(cx);
            }));
        v_flex().size_full().min_h_0().min_w_0().gap_2().text_xs().p_2()
            .child(tabs)
            .child(h_flex().gap_2().items_center()
                .child(div().flex_1().min_w_0().child(Input::new(&self.search).small().prefix(IconName::Search).cleanable(true)))
                .child(Button::new("bacnet-property-help").small().ghost().icon(IconName::Info)
                    .tooltip("Filter searches only loaded rows; it never scans devices. Indexed targets: device:389001/object-list[0] reads length; [1] reads the first object. analog-value:1/priority-array[4] reads priority 4. Null means relinquished, not missing data. Write Null to present-value at the same priority to relinquish; Read again to observe the effective value.")))
            .when(self.tab == 0, |this| this
                .child(h_flex().gap_2().items_end().flex_wrap()
                    .child(self.input("interface","Local IPv4 (advertised interface)",200.,self.connected))
                    .child(self.input("port","Local UDP port (0 = auto)",175.,self.connected))
                    .child(self.input("device","Device instance",150.,busy))
                    .child(Button::new("bacnet-browse").small().label(tr("Browse objects")).disabled(inactive).on_click(cx.listener(|this,_,_,cx|this.browse(1,cx))))
                    .child(Button::new("bacnet-next").small().label(tr("Next 32")).disabled(inactive || self.objects.next_index.is_none()).on_click(cx.listener(|this,_,_,cx|{ if let Some(next) = this.objects.next_index { this.browse(next,cx); } }))))
                .child(h_flex().gap_2().items_end().flex_wrap()
                    .child(self.input("low","Low instance",140.,busy)).child(self.input("high","High instance",140.,busy))
                    .child(Checkbox::new("bacnet-lan-consent").label(tr("Allow LAN scope")).checked(self.lan_scope).disabled(busy).on_click(cx.listener(|this,value,_,cx|{ this.lan_scope = *value; cx.notify(); })))
                    .child(Button::new("bacnet-discover").small().primary().label(tr("Discover (1 s)")).disabled(inactive).on_click(cx.listener(|this,_,_,cx|{
                        match (this.text("low",cx).parse(),this.text("high",cx).parse()) {
                            (Ok(low),Ok(high)) => this.execute(BacnetCommand::Discover { low,high,window_ms:1000,lan_scope:this.lan_scope },cx),
                            _ => this.failure("Discovery range must use unsigned integers",cx),
                        }
                    }))))
                .child("Discovery targets the connection IPv4/port only. Broadcast replies may require local port 47808. No global network scan."))
            .when(self.tab == 1, |this| this
                .child(h_flex().gap_2().items_end().flex_wrap()
                    .child(self.input("target","Object / property",330.,busy || self.polling))
                    .child(Button::new("bacnet-add-property").small().label(tr("Add")).disabled(busy || self.polling).on_click(cx.listener(|this,_,_,cx|this.add(this.text("target",cx),cx))))
                    .child(Button::new("bacnet-read-list").small().primary().label(tr("Read list")).disabled(inactive || self.draft.properties.is_empty()).on_click(cx.listener(|this,_,_,cx|this.read(cx))))
                    .child(Button::new("bacnet-property-poll").small().label(if self.polling {tr("Stop polling")} else {"Poll 1 s"}).disabled(!self.connected || self.draft.properties.is_empty() || self.cov_active).on_click(cx.listener(|this,_,_,cx|{ this.polling = !this.polling; if this.polling { this.read(cx); } cx.notify(); })))
                    .child(Button::new("bacnet-save-list").small().label(tr("Save")).on_click(cx.listener(|this,_,_,cx|{
                        match this.draft(cx) { Ok(draft) => { this.draft = draft; cx.emit(BacnetWorkspaceEvent::Save); }, Err(error) => this.failure(&error,cx) }
                    }))))
                .child(Checkbox::new("bacnet-sequential-reads").label(tr("Sequential reads (explicit fallback; never automatic)")).checked(self.sequential).disabled(busy || self.polling).on_click(cx.listener(|this,value,_,cx|{ this.sequential = *value; cx.notify(); })))
                .child("Read-only watch list: at most 32 properties. Observations are not atomic; each row retains its own timestamp/error. Polling waits 1 s after completion, stops on operation failure, and is never restored automatically."))
            .when(self.tab == 2, |this| this
                .child(h_flex().gap_2().items_end().flex_wrap()
                    .child(self.input("target","Object / present-value",330.,busy))
                    .child(self.input("lifetime","Lease seconds",110.,busy))
                    .child(Button::new("bacnet-cov-subscribe").small().primary().label(tr("Subscribe")).disabled(inactive).on_click(cx.listener(|this,_,_,cx|{
                        match this.text("lifetime",cx).parse() { Ok(lifetime) => this.execute(BacnetCommand::Subscribe { target:this.text("target",cx),lifetime,renew:this.renew },cx), Err(_) => this.failure("Lease must be an unsigned number of seconds",cx) }
                    })))
                    .child(Button::new("bacnet-cov-unsubscribe").small().label(tr("Unsubscribe")).disabled(inactive || !self.cov_active).on_click(cx.listener(|this,_,_,cx|this.execute(BacnetCommand::Unsubscribe {target:this.text("target",cx)},cx)))))
                .child(Checkbox::new("bacnet-cov-renew").label(tr("Automatically renew finite leases")).checked(self.renew).disabled(busy).on_click(cx.listener(|this,value,_,cx|{ this.renew = *value; cx.notify(); })))
                .child("True COV notifications, not read polling. Requested lease and local expiry estimates are not remote guarantees. Expired/interrupted values are stale; unsubscribe explicitly before replacing a lease."))
            .child(div().h(px(32.)).min_h(px(32.)).overflow_hidden().child(v_flex().size_full().overflow_y_scrollbar().child(self.message.clone())))
            .child(div().flex_1().min_h_0().min_w_0().overflow_hidden().child(DataTable::new(&self.table)))
            .child(h_flex().gap_2()
                .child(Button::new("bacnet-table-values").xsmall().label(tr("Values")).on_click(cx.listener(|this,_,_,cx|this.table.update(cx,|table,cx|table.scroll_to_col(0,cx)))))
                .child(Button::new("bacnet-table-time").xsmall().label(tr("Actions / Time")).on_click(cx.listener(|this,_,_,cx|this.table.update(cx,|table,cx|table.scroll_to_col(4,cx))))))
    }
}
