use super::*;
use crate::gui::industrial::dlt645::{self, Command, Request};
use gpui_kit::component::{
    input::Input,
    menu::{DropdownMenu, PopupMenuItem},
    table::{Column, DataTable, TableDelegate},
    Disableable,
};
use rustman_iot_api::dlt645::{numeric_identifier, Dlt645Read, Dlt645Reading, NUMERIC_IDENTIFIERS};
use rustman_iot_application::{Dlt645Activity, Dlt645WorkspaceDraft, Dlt645ReadCycle};
use std::collections::BTreeMap;
use tokio_util::sync::CancellationToken;
pub(super) mod connection;
use connection::ConnectionFields;
mod read_list;

pub(super) struct Dlt645WorkspaceView {
    draft: Dlt645WorkspaceDraft,
    connection: ConnectionFields,
    fields: BTreeMap<&'static str, Entity<InputState>>,
    runtime: dlt645::Handle,
    activity: Dlt645Activity,
    cancel: CancellationToken,
    next_poll: std::time::Instant,
    table: Entity<TableState<ReadingsTable>>,
    list_table: Entity<TableState<read_list::ReadListTable>>,
    tab: usize,
    cycle: Option<Dlt645ReadCycle>,
    list_polling: bool,
    pending_target: Option<Dlt645Read>,
    message: String,
}
pub(super) struct Save;
impl EventEmitter<Save> for Dlt645WorkspaceView {}
impl Dlt645WorkspaceView {
    pub(super) fn new(
        draft: Dlt645WorkspaceDraft,
        runtime: dlt645::Handle,
        mut events: tokio::sync::mpsc::Receiver<dlt645::Event>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let fields = [
            ("meter", draft.meter.clone()),
            ("identifier", draft.identifier.clone()),
            ("poll", draft.poll_interval_ms.to_string()),
        ]
        .into_iter()
        .map(|(key, value)| {
            (
                key,
                cx.new(|cx| InputState::new(window, cx).default_value(value)),
            )
        })
        .collect();
        cx.spawn(async move |entity, cx| {
            while let Some(event) = events.recv().await {
                if entity
                    .update(cx, |this, cx| this.complete(event, cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        cx.spawn(async move |entity, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(100))
                .await;
            if entity
                .update(cx, |this, cx| {
                    if this.activity.polling
                        && !this.activity.pending()
                        && std::time::Instant::now() >= this.next_poll
                    {
                        if this.list_polling { this.start_cycle(cx); } else { this.read(cx); }
                    }
                })
                .is_err()
            {
                break;
            }
        })
        .detach();
        let owner = cx.entity().downgrade();
        let list_table = cx.new(|cx| TableState::new(read_list::ReadListTable {
            owner, rows: draft.read_list.clone(), busy: false, editing: None,
        }, window, cx));
        Self {
            list_table, tab: 0, cycle: None, list_polling: false, pending_target: None,
            connection: ConnectionFields::new(&draft, window, cx),
            draft,
            fields,
            runtime,
            activity: Dlt645Activity::default(),
            cancel: CancellationToken::new(),
            next_poll: std::time::Instant::now(),
            table: cx.new(|cx| TableState::new(ReadingsTable { rows: Vec::new() }, window, cx)),
            message:
                "Disconnected. Configure an explicit meter address; no network or bus scanning."
                    .into(),
        }
    }
    fn draft(&self, cx: &App) -> Result<Dlt645WorkspaceDraft, String> {
        let text = |key| self.fields[key].read(cx).value().trim().to_string();
        let mut draft = self.connection.capture(self.draft.clone(), cx)?;
        draft.meter = text("meter");
        draft.identifier = text("identifier");
        draft.poll_interval_ms = text("poll")
            .parse()
            .map_err(|_| "Polling interval must be numeric")?;
        draft.connection()?;
        draft.read()?;
        Ok(draft)
    }
    pub(super) fn saved_draft(&self, cx: &App) -> Dlt645WorkspaceDraft {
        self.draft(cx).unwrap_or_else(|_| self.draft.clone())
    }
    fn send(&mut self, command: Command, cx: &mut Context<Self>) {
        let id = uuid::Uuid::new_v4().to_string();
        if !self.activity.begin(id.clone()) {
            return;
        }
        self.pending_target = match &command { Command::Read(target) => Some(target.clone()), _ => None };
        if let Err(error) = self.runtime.send(Request {
            id: id.clone(),
            command,
            cancel: self.cancel.clone(),
        }) {
            self.activity.finish(&id, false);
            self.cancel.cancel();
            self.cycle = None;
            self.pending_target = None;
            self.message = error;
        } else {
            self.message = "Operation pending...".into();
        }
        cx.notify();
    }
    fn connect(&mut self, cx: &mut Context<Self>) {
        if self.has_list_edit(cx) { return; }
        let result = self.draft(cx).and_then(|draft| {
            let connection = draft.connection()?;
            self.draft = draft;
            Ok(connection)
        });
        match result {
            Ok(connection) => {
                self.cancel.cancel();
                self.cancel = CancellationToken::new();
                self.send(Command::Connect(connection), cx);
            }
            Err(error) => {
                self.message = error;
                cx.notify();
            }
        }
    }
    fn read(&mut self, cx: &mut Context<Self>) {
        if !self.activity.connected || self.activity.pending() || self.has_list_edit(cx) {
            return;
        }
        self.cycle = None;
        self.list_polling = false;
        match self.draft(cx).and_then(|draft| {
            let read = draft.read()?;
            self.draft = draft;
            Ok(read)
        }) {
            Ok(read) => self.send(Command::Read(read), cx),
            Err(error) => {
                self.activity.polling = false;
                self.message = error;
                cx.notify();
            }
        }
    }
    fn stop(&mut self, cx: &mut Context<Self>) {
        self.cancel.cancel();
        self.activity.stop();
        self.cycle = None;
        self.pending_target = None;
        self.list_polling = false;
        self.message = "Stopped. Retained readings are stale; reconnect manually.".into();
        cx.notify();
    }
    fn complete(&mut self, event: dlt645::Event, cx: &mut Context<Self>) {
        if !self.activity.finish(&event.id, event.result.is_ok()) {
            return;
        }
        self.next_poll =
            std::time::Instant::now() + Duration::from_millis(self.draft.poll_interval_ms);
        let target = self.pending_target.take();
        let result = event.result.and_then(|reading| {
            if let Some(reading) = &reading {
                if !target.as_ref().is_some_and(|target| target.meter == reading.meter && target.identifier == reading.identifier) {
                    return Err("Meter response did not match the requested meter/identifier".into());
                }
                if let Some(cycle) = &mut self.cycle { cycle.accept(reading)?; }
            }
            Ok(reading)
        });
        match result {
            Ok(Some(reading)) => {
                self.message = if self.activity.polling {
                    "Polling; newest readings first (maximum 128)."
                } else {
                    "Read completed."
                }
                .into();
                self.table.update(cx, |table, cx| {
                    let rows = &mut table.delegate_mut().rows;
                    rows.insert(0, ReadObservation { target: target.expect("validated target"), result: Ok(reading) });
                    rows.truncate(128);
                    table.refresh(cx);
                });
            }
            Ok(None) => {
                self.message = "Transport open; meter availability is verified by Read.".into()
            }
            Err(error) => {
                self.cancel.cancel();
                self.activity.stop();
                self.cycle = None;
                self.list_polling = false;
                if let Some(target) = target {
                    self.table.update(cx, |table, cx| {
                        table.delegate_mut().rows.insert(0, ReadObservation { target, result: Err(error.clone()) });
                        table.delegate_mut().rows.truncate(128); table.refresh(cx);
                    });
                }
                self.message = format!("{error}. List aborted; remaining targets were not read. Reconnect required.");
            }
        }
        if self.cycle.is_some() { self.next_target(cx); }
        cx.notify();
    }
    fn field(&self, key: &'static str, label: &'static str, width: f32) -> impl IntoElement {
        v_flex().w(px(width)).gap_1().text_xs().child(label).child(
            Input::new(&self.fields[key])
                .with_size(FORM_CONTROL_SIZE)
                .w_full()
                .disabled(self.activity.pending() || self.activity.polling),
        )
    }
}
impl Drop for Dlt645WorkspaceView {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}
impl Render for Dlt645WorkspaceView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let active = self.activity.connected || self.activity.pending();
        let editing = self.has_list_edit(cx);
        let list_busy = self.activity.pending() || self.activity.polling;
        let owner = cx.entity().downgrade();
        self.list_table.update(cx, |table, cx| { if table.delegate().busy != list_busy { table.delegate_mut().busy = list_busy; cx.notify(); } });
        let actions = h_flex().gap(WORKSPACE_GAP).flex_shrink_0()
            .child(form_action("dlt645-connect").primary().label(if active { tr("Disconnect / Cancel") } else { tr("Connect") })
                .on_click(cx.listener(|this,_,_,cx| if this.activity.connected || this.activity.pending() { this.stop(cx); } else { this.connect(cx); })))
            .child(Button::new("dlt645-save").with_size(FORM_CONTROL_SIZE).label(tr("Save"))
                .tooltip(tr("Save connection and inactive read-list definitions")).disabled(editing)
                .on_click(cx.listener(|this,_,_,cx| { match this.draft(cx) { Ok(draft) => { this.draft = draft; cx.emit(Save); }, Err(error) => this.message = error } cx.notify(); })));
        v_flex().size_full().min_h_0().min_w_0().gap(WORKSPACE_GAP)
            .child(v_flex().flex_shrink_0().p(PANEL_PADDING).bg(cx.theme().secondary).rounded(cx.theme().radius)
                .child(self.connection.render(active, false, Some(actions.into_any_element()), cx, |this| &mut this.connection)))
            .child(div().text_xs().text_color(cx.theme().muted_foreground).child("Experimental DL/T 645-2007 | Read only | Serial or transparent TCP gateway, not Modbus TCP | No 1997, broadcast or meter writes"))
            .child(h_flex().flex_wrap().items_end().gap_2()
                .child(self.field("meter", "Meter address (12 digits)", 220.))
                .child(self.field("identifier", "Identifier (8 hex digits)", 190.))
                .child(Button::new("dlt645-identifiers").with_size(FORM_CONTROL_SIZE).label(tr("Identifiers"))
                    .tooltip("Choose a qualified scalar identifier; changes the draft only and sends nothing")
                    .disabled(list_busy || editing).dropdown_menu(move |mut menu, _, _| {
                        for entry in NUMERIC_IDENTIFIERS {
                            let owner = owner.clone();
                            menu = menu.item(PopupMenuItem::new(format!("{:08X} - {} ({})", entry.identifier, entry.label, entry.unit))
                                .on_click(move |_, window, cx| { let _ = owner.update(cx, |this, cx| {
                                    if this.activity.pending() || this.activity.polling || this.has_list_edit(cx) { return; }
                                    this.fields["identifier"].update(cx, |field, cx| field.set_value(format!("{:08X}", entry.identifier), window, cx));
                                    this.message = "Identifier selected in draft; nothing sent. Read explicitly or add to the read list.".into();
                                    cx.notify();
                                }); }));
                        }
                        menu
                    }))
                .child(self.field("poll", "Poll interval ms", 140.))
                .child(Button::new("dlt645-add-target").with_size(FORM_CONTROL_SIZE).label(tr("Add to list")).disabled(list_busy || editing).on_click(cx.listener(|this,_,_,cx|this.add_target(cx))))
                .child(Button::new("dlt645-read").with_size(FORM_CONTROL_SIZE).primary().label(tr("Read current")).disabled(!self.activity.connected || self.activity.pending() || self.activity.polling || editing)
                    .on_click(cx.listener(|this,_,_,cx| this.read(cx))))
                .child(Button::new("dlt645-poll").with_size(FORM_CONTROL_SIZE).label(tr("Poll current")).disabled(!self.activity.connected || self.activity.pending() || self.activity.polling || editing)
                    .on_click(cx.listener(|this,_,_,cx| { this.activity.polling = true; this.read(cx); })))
                .child(Button::new("dlt645-stop").with_size(FORM_CONTROL_SIZE).label(tr("Stop")).disabled(!active)
                    .on_click(cx.listener(|this,_,_,cx| this.stop(cx))))
                .child(Button::new("dlt645-clear").with_size(FORM_CONTROL_SIZE).label(tr("Clear"))
                    .on_click(cx.listener(|this,_,_,cx| { this.table.update(cx, |table,cx| { table.delegate_mut().rows.clear(); table.refresh(cx); }); cx.notify(); }))))
            .child(div().text_xs().child("Qualified numeric reads: forward/reverse energy, A/B/C voltage and frequency. Other identifiers retain raw decoded data without inferred units; signed current and power interpretation are not qualified."))
            .child(div().text_sm().child(self.message.clone()))
            .child(super::ui_layout::workspace_tabs("meter-workspace-tabs").selected_index(self.tab)
                .child(Tab::new().label(tr("Readings (retained history)")))
                .child(Tab::new().label(format!("Read list ({})", self.draft.read_list.len())))
                .on_click(cx.listener(|this, tab: &usize, _, cx| { if !this.has_list_edit(cx) { this.tab = *tab; cx.notify(); } })))
            .when(self.tab == 1, |view| view.child(h_flex().gap_2().flex_wrap()
                .child(Button::new("meter-read-list").small().primary().label(tr("Read list")).disabled(!self.activity.connected || list_busy || editing || self.draft.read_list.is_empty()).on_click(cx.listener(|this,_,_,cx|this.start_cycle(cx))))
                .child(Button::new("meter-poll-list").small().label(tr("Poll list")).disabled(!self.activity.connected || list_busy || editing || self.draft.read_list.is_empty()).on_click(cx.listener(|this,_,_,cx| { this.list_polling = true; this.activity.polling = true; this.start_cycle(cx); })))
                .child("32 targets maximum; sequential, non-atomic reads on one bus. First error aborts the list; no retry. Save restores definitions only.")))
            .child(div().flex_1().min_h_0().min_w_0().overflow_hidden().child(if self.tab == 1 { DataTable::new(&self.list_table).into_any_element() } else { DataTable::new(&self.table).into_any_element() }))
    }
}
struct ReadingsTable {
    rows: Vec<ReadObservation>,
}
struct ReadObservation { target: Dlt645Read, result: Result<Dlt645Reading, String> }
impl TableDelegate for ReadingsTable {
    fn columns_count(&self, _: &App) -> usize {
        7
    }
    fn rows_count(&self, _: &App) -> usize {
        self.rows.len()
    }
    fn column(&self, index: usize, _: &App) -> Column {
        let (id, label, width) = [
            ("meter", "Meter", 160.),
            ("identifier", "Identifier", 115.),
            ("value", "Value", 120.),
            ("unit", "Unit", 70.),
            ("raw", "Decoded data (hex)", 230.),
            ("received", "Received (Unix ms)", 170.),
            ("status", "Status / Error", 350.),
        ][index];
        Column::new(id, label)
            .width(px(width))
            .movable(false)
            .selectable(false)
    }
    fn render_td(
        &mut self,
        row: usize,
        col: usize,
        _: &mut Window,
        _: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let observation = &self.rows[row];
        if let Err(error) = &observation.result {
            return div().text_xs().child(match col { 0 => observation.target.meter.clone(), 1 => format!("{:08X}", observation.target.identifier), 6 => error.clone(), _ => "--".into() });
        }
        let row = observation.result.as_ref().expect("checked reading");
        let value = match col {
            0 => row.meter.clone(),
            1 => format!("{:08X}", row.identifier),
            2 => row.value.map_or_else(|| "--".into(), |v| numeric_identifier(row.identifier)
                .map_or_else(|| v.to_string(), |entry| format!("{v:.precision$}", precision = entry.decimals))),
            3 => row.unit.clone().unwrap_or_else(|| "--".into()),
            4 => row
                .raw
                .iter()
                .map(|byte| format!("{byte:02X}"))
                .collect::<Vec<_>>()
                .join(" "),
            5 => row.received_unix_ms.to_string(),
            _ => "Observed (non-atomic)".into(),
        };
        div().text_xs().child(value)
    }
}
