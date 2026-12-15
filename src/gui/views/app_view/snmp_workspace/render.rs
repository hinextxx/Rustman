use super::super::ui_layout::CONTROL_GAP;
use super::*;
use gpui_kit::component::{button::ButtonGroup, input::Input, table::DataTable, Disableable};

impl SnmpWorkspaceView {
    fn field(
        &self,
        key: &'static str,
        label: &'static str,
        width: ConnectionWidth,
        disabled: bool,
        window: &Window,
        cx: &App,
    ) -> Div {
        connection_field(
            label,
            width,
            Input::new(&self.fields[key])
                .aria_label(label)
                .with_size(FORM_CONTROL_SIZE)
                .w_full()
                .disabled(disabled),
            window,
            cx,
        )
    }
}
impl Render for SnmpWorkspaceView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let active = self.activity.connected || self.activity.pending();
        let busy = self.activity.pending() || self.activity.polling;
        let mut modes = ButtonGroup::new("snmp-read-mode")
            .with_size(FORM_CONTROL_SIZE)
            .compact()
            .outline()
            .disabled(busy);
        for mode in SnmpReadMode::ALL {
            modes = modes.child(
                Button::new(mode.label())
                    .label(mode.label())
                    .selected(self.draft.mode == mode),
            );
        }
        let modes = modes.on_click(cx.listener(|this, indices: &Vec<usize>, _, cx| {
            if let Some(mode) = indices
                .last()
                .and_then(|index| SnmpReadMode::ALL.get(*index))
            {
                this.draft.mode = *mode;
                cx.notify();
            }
        }));
        let connection = ui_layout::connection_row()
            .child(self.field(
                "host",
                "Host",
                ConnectionWidth::text("127.0.0.1", 260.),
                active,
                window,
                cx,
            ))
            .child(self.field(
                "port",
                "Port",
                ConnectionWidth::text("65535", 92.),
                active,
                window,
                cx,
            ))
            .child(self.field(
                "community",
                "Community (not saved)",
                ConnectionWidth::text("community", 220.),
                active,
                window,
                cx,
            ))
            .child(self.field(
                "timeout",
                "Timeout ms",
                ConnectionWidth::text("30000", 110.),
                active,
                window,
                cx,
            ))
            .child(
                ui_layout::stateful_action(
                    "snmp-connect",
                    ["Connect", "Disconnect", "Cancel"],
                    window,
                    cx,
                )
                .primary()
                .label(if self.activity.pending() {
                    tr("Cancel")
                } else if active {
                    tr("Disconnect")
                } else {
                    tr("Connect")
                })
                .on_click(cx.listener(|this, _, _, cx| {
                    if this.activity.connected || this.activity.pending() {
                        this.stop(cx);
                    } else {
                        this.connect(cx);
                    }
                })),
            )
            .child(
                form_action("snmp-save")
                    .label(tr("Save"))
                    .tooltip(
                        "Save inactive definitions only; the community is never saved or exported",
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        match this.capture(cx) {
                            Ok(draft) => {
                                this.draft = draft;
                                this.message =
                                    "Save requested; credentials and runtime state are excluded."
                                        .into();
                                cx.emit(Save);
                            }
                            Err(error) => this.message = error,
                        }
                        cx.notify();
                    })),
            );
        let request = ui_layout::connection_row()
            .child(modes)
            .child(self.field(
                "oids",
                if self.draft.mode == SnmpReadMode::Walk {
                    "Numeric subtree root"
                } else {
                    "Numeric OIDs (space or comma separated)"
                },
                ConnectionWidth::text("1.3.6.1.2.1.1.1.0", 580.),
                busy,
                window,
                cx,
            ))
            .when(self.draft.mode == SnmpReadMode::GetBulk, |row| {
                row.child(self.field(
                    "repetitions",
                    "Repetitions",
                    ConnectionWidth::text("16", 95.),
                    busy,
                    window,
                    cx,
                ))
            })
            .when(self.draft.mode == SnmpReadMode::Walk, |row| {
                row.child(self.field(
                    "rows",
                    "Row limit",
                    ConnectionWidth::text("512", 95.),
                    busy,
                    window,
                    cx,
                ))
                .child(self.field(
                    "pages",
                    "Page limit",
                    ConnectionWidth::text("64", 95.),
                    busy,
                    window,
                    cx,
                ))
            })
            .child(self.field(
                "poll",
                "Poll interval ms",
                ConnectionWidth::text("60000", 125.),
                busy,
                window,
                cx,
            ));
        v_flex().size_full().min_h_0().min_w_0().gap(WORKSPACE_GAP)
            .child(v_flex().flex_shrink_0().p(PANEL_PADDING).gap(CONTROL_GAP).bg(cx.theme().secondary).rounded(cx.theme().radius)
                .child(connection)
                .child(div().text_xs().text_color(cx.theme().muted_foreground)
                    .child("Experimental SNMP v2c / UDP. Community and payload travel in plaintext; trusted networks only. Read-only; v3 and SET unavailable.")))
            .child(request)
            .child(h_flex().flex_wrap().gap(CONTROL_GAP)
                .child(form_action("snmp-read").primary().label(tr("Read")).disabled(!self.activity.connected || busy)
                    .on_click(cx.listener(|this, _, _, cx| this.read(cx))))
                .child(ui_layout::stateful_action("snmp-poll", ["Stop polling", "Poll"], window, cx).label(if self.activity.polling { tr("Stop polling") } else { tr("Poll") })
                    .disabled(!self.activity.connected || (self.activity.pending() && !self.activity.polling))
                    .tooltip("Explicit reads, one at a time; interval starts after completion. Stop lets a pending read finish; Cancel retires the connection.")
                    .on_click(cx.listener(|this, _, _, cx| { if this.activity.polling { this.pause_polling(cx); } else { this.activity.polling = true; this.read(cx); } })))
                .child(form_action("snmp-copy").label(tr("Copy observed JSON")).disabled(self.table.read(cx).delegate().rows.is_empty())
                    .on_click(cx.listener(|this, _, _, cx| { match serde_json::to_string_pretty(&this.table.read(cx).delegate().rows) {
                        Ok(text) => { cx.write_to_clipboard(ClipboardItem::new_string(text)); this.message = "Copied retained observations; no community or connection configuration included.".into(); },
                        Err(_) => this.message = "Observation copy failed".into(),
                    } cx.notify(); })))
                .child(form_action("snmp-clear").label(tr("Clear observations")).disabled(busy || self.table.read(cx).delegate().rows.is_empty())
                    .on_click(cx.listener(|this, _, _, cx| { this.clear_rows(cx); this.message = "Observations cleared; definitions unchanged.".into(); cx.notify(); }))))
            .child(div().flex_shrink_0().text_xs().child(self.message.clone()))
            .child(div().flex_1().min_h_0().min_w_0().overflow_hidden().child(DataTable::new(&self.table)))
    }
}
