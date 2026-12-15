use super::*;
use crate::gui::industrial::IndustrialCommand;
use gpui_kit::component::{checkbox::Checkbox, select::Select};
use gpui_kit::component::{
    input::Input,
    table::{Column, DataTable, TableDelegate},
    Disableable,
};
use rustman_iot_api::iec104::Iec104LinkState;
use rustman_iot_api::iec104::{Iec104Command, Iec104Snapshot, SUPPORT_NOTICE};
use rustman_iot_api::iec104::{Iec104Control, Iec104OperationState};
use rustman_iot_application::{iec104_quality_description, Iec104Activity, Iec104WorkspaceDraft};
use std::collections::BTreeMap;
mod controls;

pub(super) enum Iec104WorkspaceEvent {
    Command(Box<IndustrialCommand>),
    Save,
}
pub(super) struct Iec104WorkspaceView {
    draft: Iec104WorkspaceDraft,
    fields: BTreeMap<&'static str, Entity<InputState>>,
    snapshot: Iec104Snapshot,
    table: Entity<TableState<TelemetryTable>>,
    activity: Iec104Activity,
    details: bool,
    allow_controls: bool,
    control_kind: Entity<SelectState<SearchableVec<&'static str>>>,
    preview: Option<Iec104Control>,
    validation: Option<String>,
    tab: usize,
    message: String,
}
impl EventEmitter<Iec104WorkspaceEvent> for Iec104WorkspaceView {}

impl Iec104WorkspaceView {
    pub(super) fn new(
        draft: Iec104WorkspaceDraft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let fields = [
            ("host", draft.host.clone()),
            ("port", draft.port.to_string()),
            ("ca", draft.common_address.to_string()),
            ("timeout", draft.timeout_ms.to_string()),
            ("ioa", "100".into()),
            ("control_value", "false".into()),
        ]
        .into_iter()
        .map(|(key, value)| {
            (
                key,
                cx.new(|cx| InputState::new(window, cx).default_value(value)),
            )
        })
        .collect();
        cx.spawn(async move |entity, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(500))
                .await;
            if entity
                .update(cx, |this, cx| {
                    if this.activity.connected() {
                        this.execute(Iec104Command::Snapshot, cx);
                    }
                })
                .is_err()
            {
                break;
            }
        })
        .detach();
        Self { draft, fields, snapshot: Default::default(),
            table: cx.new(|cx| TableState::new(TelemetryTable { rows: Vec::new(), events: false }, window,cx)),
            activity: Iec104Activity::default(), details: false, tab: 0,
            allow_controls: false, preview: None, validation: None,
            control_kind: cx.new(|cx| SelectState::new(SearchableVec::new(vec!["Single", "Double", "Float setpoint"]), Some(IndexPath::default().row(0)), window,cx)),
            message: "Connect to a trusted station, then run general interrogation. No automatic network scan.".into() }
    }
    fn text(&self, key: &str, cx: &App) -> String {
        self.fields[key].read(cx).value().trim().to_string()
    }
    fn draft(&self, cx: &App) -> Result<Iec104WorkspaceDraft, String> {
        let draft = Iec104WorkspaceDraft {
            host: self.text("host", cx),
            port: self
                .text("port", cx)
                .parse()
                .map_err(|_| "Port must be numeric")?,
            common_address: self
                .text("ca", cx)
                .parse()
                .map_err(|_| "Common address must be numeric")?,
            timeout_ms: self
                .text("timeout", cx)
                .parse()
                .map_err(|_| "Timeout must be numeric")?,
        };
        draft.connection_options()?;
        Ok(draft)
    }
    pub(super) fn saved_draft(&self, cx: &App) -> Iec104WorkspaceDraft {
        self.draft(cx).unwrap_or_else(|_| self.draft.clone())
    }
    pub(super) fn connection(&mut self, connected: bool, cx: &mut Context<Self>) {
        self.preview = None;
        let failed = self.activity.link == Iec104LinkState::Failed;
        self.activity.connection_changed(connected);
        if connected {
            self.snapshot = Default::default();
            self.message = "STARTDT confirmed; ready for general interrogation".into();
        } else if failed {
            self.activity.fail();
        }
        if !connected {
            self.message = disconnected_message(&self.message, failed);
            self.snapshot.link = self.activity.link;
        }
        self.refresh(cx);
    }
    pub(super) fn failure(&mut self, message: &str, cx: &mut Context<Self>) {
        self.activity.fail();
        self.message = message.into();
        cx.notify();
    }
    fn execute(&mut self, command: Iec104Command, cx: &mut Context<Self>) {
        let request_id = uuid::Uuid::new_v4().to_string();
        let admitted = if command == Iec104Command::Snapshot {
            self.activity.begin_refresh(request_id.clone())
        } else {
            self.activity.begin_action(request_id.clone())
        };
        if !admitted {
            return;
        }
        if command != Iec104Command::Snapshot {
            self.snapshot.operation = Iec104OperationState::Pending;
            self.message = if matches!(command, Iec104Command::Control(_)) {
                "Control pending; do not replay"
            } else {
                "General interrogation pending..."
            }
            .into();
        }
        cx.emit(Iec104WorkspaceEvent::Command(Box::new(
            IndustrialCommand::Iec104Workspace {
                run_id: request_id,
                command,
            },
        )));
        cx.notify();
    }
    pub(super) fn result(
        &mut self,
        run_id: &str,
        result: Result<Iec104Snapshot, String>,
        cx: &mut Context<Self>,
    ) {
        if !self.activity.finish(run_id, result.as_ref().ok()) {
            return;
        }
        match result {
            Ok(snapshot) => {
                self.message = snapshot.message.clone();
                self.snapshot = snapshot;
            }
            Err(error) => {
                self.message = error;
            }
        }
        self.refresh(cx);
    }
    fn refresh(&mut self, cx: &mut Context<Self>) {
        let rows = if self.tab == 1 {
            self.snapshot
                .events
                .iter()
                .rev()
                .map(|s| {
                    vec![
                        s.sequence.to_string(),
                        received_time(s.received_ms),
                        s.message.clone(),
                    ]
                })
                .collect()
        } else {
            self.snapshot
                .points
                .iter()
                .map(|p| {
                    vec![
                        format!("{}:{}", p.common_address, p.ioa),
                        p.type_name.clone(),
                        crate::gui::industrial::display_data_value(&p.value).to_string(),
                        iec104_quality_description(&p.quality),
                        p.cause.clone(),
                        received_time(p.received_ms),
                    ]
                })
                .collect()
        };
        self.table.update(cx, |table, cx| {
            table.delegate_mut().rows = rows;
            table.delegate_mut().events = self.tab == 1;
            table.refresh(cx);
        });
        cx.notify();
    }
    fn input(&self, key: &'static str, label: &'static str, width: f32) -> impl IntoElement {
        v_flex().w(px(width)).gap_1().child(label).child(
            Input::new(&self.fields[key])
                .disabled(self.activity.connected() || self.activity.action_pending()),
        )
    }
}
impl Render for Iec104WorkspaceView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex().size_full().min_h_0().min_w_0().gap(WORKSPACE_GAP)
            .child(h_flex().gap_2().items_end().flex_wrap().p(PANEL_PADDING).rounded(cx.theme().radius).bg(cx.theme().secondary).text_xs()
                .child(self.input("host","Station IPv4",210.)).child(self.input("port","TCP port",105.))
                .child(self.input("ca","Common address",140.)).child(self.input("timeout","Timeout ms",120.))
                .child(Button::new("iec104-connect").with_size(FORM_CONTROL_SIZE).primary()
                    .label(match self.activity.link { Iec104LinkState::Connected => "Disconnect", Iec104LinkState::Connecting => "Connecting...", Iec104LinkState::Disconnecting => "Disconnecting...", _ => "Connect" })
                    .disabled(self.activity.action_pending()).on_click(cx.listener(|this,_,_,cx| {
                        let request_id = uuid::Uuid::new_v4().to_string();
                        let command = if this.activity.connected() { IndustrialCommand::Disconnect } else {
                            let draft = match this.draft(cx) { Ok(d) => d, Err(e) => { this.failure(&e,cx); return; } };
                            let mut options = draft.connection_options().expect("validated draft");
                            options.endpoint.options.insert("allow_controls".into(), this.allow_controls.to_string()); this.draft = draft;
                            IndustrialCommand::ConnectIec104 { run_id: request_id.clone(), options }
                        };
                        if !this.activity.begin_connection(request_id) { return; } cx.emit(Iec104WorkspaceEvent::Command(Box::new(command))); cx.notify();
                    }))))
            .child(div().text_xs().text_color(cx.theme().muted_foreground).child(SUPPORT_NOTICE))
            .child(h_flex().gap_2()
                .child(Button::new("iec104-interrogate").with_size(FORM_CONTROL_SIZE).primary().label(tr("General interrogation"))
                    .disabled(!self.activity.connected() || self.activity.action_pending()).on_click(cx.listener(|this,_,_,cx|this.execute(Iec104Command::Interrogate,cx))))
                .child(Button::new("iec104-save").with_size(FORM_CONTROL_SIZE).label(tr("Save connection"))
                    .on_click(cx.listener(|this,_,_,cx|match this.draft(cx) {
                        Ok(draft) => { this.draft=draft; cx.emit(Iec104WorkspaceEvent::Save); },Err(e)=>this.failure(&e,cx)
                    })))
                .child(Checkbox::new("iec104-enable-controls").label(tr("Enable direct controls (not saved)")).checked(self.allow_controls)
                    .disabled(self.activity.connected() || self.activity.action_pending())
                    .on_click(cx.listener(|this, enabled: &bool,_,cx| {this.allow_controls = *enabled; this.preview = None; cx.notify();}))))
            .child(super::ui_layout::workspace_tabs("iec104-data-tabs").selected_index(self.tab)
                .child(Tab::new().label(tr("Points"))).child(Tab::new().label(tr("Events"))).child(Tab::new().label(tr("Controls")))
                .on_click(cx.listener(|this,index:&usize,_,cx| {this.tab = *index;this.refresh(cx);})))
            .child(h_flex().gap_2().min_w_0()
                .child(div().flex_1().min_w_0().text_sm().child(format!("{:?} / {:?} | {} ASDUs | {} unsupported | {} events discarded{}",
                    self.activity.link, self.snapshot.operation, self.snapshot.received_asdus, self.snapshot.unsupported_asdus, self.snapshot.events_discarded,
                    if !self.activity.connected() && !self.snapshot.points.is_empty() { " | STALE VALUES" } else { "" })))
                .child(Button::new("iec104-details").small().label(if self.details { tr("Hide details") } else { tr("Details") })
                    .on_click(cx.listener(|this,_,_,cx| {this.details = !this.details; cx.notify();}))))
            .child(div().text_sm().child(if self.snapshot.operation == Iec104OperationState::ConfirmedUnverified {
                "Control confirmed; completion unverified. Reconnect and read back. See Details.".to_string()
            } else if self.snapshot.operation == Iec104OperationState::UnknownOutcome {
                "Operation outcome unknown. Do not replay automatically; see Details.".to_string()
            } else if self.activity.link == Iec104LinkState::Failed {
                "IEC104 operation failed. Open Details for the technical error; reconnect manually.".to_string()
            } else { self.message.clone() }))
            .when(self.details, |this| this.child(div().max_h(px(100.)).overflow_y_scrollbar().text_xs().child(self.message.clone())))
            .child(div().flex_1().min_h_0().min_w_0().overflow_hidden().child(if self.tab == 2 {
                self.render_controls(cx).into_any_element()
            } else { DataTable::new(&self.table).into_any_element() }))
            .child(div().text_xs().text_color(cx.theme().muted_foreground)
                .child("M_SP_NA_1 / M_DP_NA_1 / M_ME_NB_1 / M_ME_NC_1. Quality is retained as a bit mask; time is local receive time. Events are decoded summaries, not raw frames."))
    }
}

struct TelemetryTable {
    rows: Vec<Vec<String>>,
    events: bool,
}
impl TableDelegate for TelemetryTable {
    fn columns_count(&self, _: &App) -> usize {
        if self.events {
            3
        } else {
            6
        }
    }
    fn rows_count(&self, _: &App) -> usize {
        self.rows.len()
    }
    fn column(&self, index: usize, _: &App) -> Column {
        let (id, label, width) = if self.events {
            [
                ("sequence", "Sequence", 100.),
                ("time", "Received (UTC / Unix ms)", 280.),
                ("event", "Newest decoded events", 720.),
            ][index]
        } else {
            [
                ("address", "CA:IOA", 115.),
                ("type", "Type", 165.),
                ("value", "Value", 160.),
                ("quality", "Quality", 190.),
                ("cause", "Cause", 190.),
                ("received", "Received (UTC / Unix ms)", 280.),
            ][index]
        };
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
        div().text_xs().child(self.rows[row][col].clone())
    }
}

fn disconnected_message(previous: &str, failed: bool) -> String {
    if failed {
        previous.into()
    } else {
        "Disconnected; retained values are stale. Reconnect manually to resume.".into()
    }
}

fn received_time(ms: u64) -> String {
    i64::try_from(ms)
        .ok()
        .and_then(chrono::DateTime::<chrono::Utc>::from_timestamp_millis)
        .map_or_else(
            || ms.to_string(),
            |time| format!("{} / {ms}", time.format("%Y-%m-%d %H:%M:%S%.3f")),
        )
}
