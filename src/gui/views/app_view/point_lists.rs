use super::*;
use gpui_kit::component::{
    checkbox::Checkbox,
    input::Input,
    table::{Column, DataTable, TableDelegate},
    Disableable,
};
use rustman_iot_api::{DataValue, ProtocolId};
use rustman_iot_application::{Point, PointList, PointSample, PointWritePreview};
use std::collections::{BTreeMap, BTreeSet};
use rustman_iot_application::point_management::{self, PointEdit};
mod management;
mod authoring;
pub(super) use authoring::{PointNavigation, PointAuthoringScope};
const POINT_TYPES: &[&str] = &[
    "uint16", "int16", "uint32", "int32", "uint64", "int64", "float32", "float64", "bool", "byte",
    "bytes", "dint", "real", "string", "dint[]", "real[]", "udt",
];
mod exchange;
mod values;
pub(super) use exchange::PointExchangeScope;
mod table;
mod inline;
mod write_preview;
mod view;
use table::PointTable;

pub(super) enum PointListEvent {
    Navigate(PointNavigation),
    Import,
    Paste,
    Delete(PointEdit),
    Export(crate::gui::industrial::definition_exchange::PointTableFormat),
    ExportValues,
    BatchWrite,
    Command(Box<IndustrialCommand>),
    Save,
}

pub(super) struct PointListsView {
    scope_revision: u64,
    selected_points: BTreeSet<String>,
    search: Entity<InputState>,
    trend: super::industrial_trend::IndustrialTrend,
    drafts: Vec<PointList>,
    protocol: ProtocolId,
    selected: Option<usize>,
    connected: Option<ProtocolId>,
    data_type: Entity<SelectState<SearchableVec<&'static str>>>,
    fields: BTreeMap<&'static str, Entity<InputState>>,
    table: Entity<TableState<PointTable>>,
    samples: BTreeMap<String, PointSample>,
    fresh: BTreeSet<String>,
    run_id: Option<String>,
    cancel: tokio_util::sync::CancellationToken,
    running: bool,
    writing: bool,
    write_target: Option<(String, String)>,
    write_feedback: BTreeMap<(String, String), String>,
    editor: bool,
    editing: Option<String>,
    one_based: bool,
    byte_swap: bool,
    low_word_first: bool,
    verify: bool,
    typed_write: bool,
    preview_revision: u64,
    preview_target: Option<(String, String)>,
    preview: Option<PointWritePreview>,
    message: String,
    recover_reads: bool,
    recovery: rustman_iot_application::read_recovery::ReadRecoveryStatus,
    recovery_message: Option<String>,
}

impl EventEmitter<PointListEvent> for PointListsView {}

impl PointListsView {
    pub(super) fn new(drafts: Vec<PointList>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let owner = cx.entity().downgrade();
        let fields = [
            ("list", "Point list"),
            ("interval", "1000"),
            ("name", "Point"),
            ("target", "holding:0"),
            ("count", "1"),
            ("type", "uint16"),
            ("unit", "1"),
            ("scale", "1"),
            ("offset", "0"),
            ("write", "0"),
        ]
        .into_iter()
        .map(|(key, value)| {
            (
                key,
                cx.new(|cx| InputState::new(window, cx).default_value(value)),
            )
        })
        .collect();
        let selected = drafts
            .iter()
            .position(|d| d.protocol == ProtocolId::ModbusTcp);
        let search = cx.new(|cx| InputState::new(window, cx).localized_placeholder("Search name, target, type or unit", window, cx));
        cx.subscribe(&search, |this, _, _: &gpui_kit::component::input::InputEvent, cx| this.refresh(cx)).detach();
        let mut view = Self {
            search,
            selected_points: BTreeSet::new(),
            trend: Default::default(),
            drafts,
            selected,
            protocol: ProtocolId::ModbusTcp,
            connected: None,
            data_type: cx.new(|cx| {
                SelectState::new(
                    SearchableVec::new(POINT_TYPES.to_vec()),
                    Some(IndexPath::default().row(0)),
                    window,
                    cx,
                )
            }),
            fields,
            table: cx.new(|cx| {
                TableState::new(
                    PointTable {
                        owner,
                        rows: Vec::new(),
                        busy: false,
                        editing: None,
                    },
                    window,
                    cx,
                )
            }),
            scope_revision: 0,
            samples: BTreeMap::new(),
            fresh: BTreeSet::new(),
            run_id: None,
            cancel: Default::default(),
            running: false,
            writing: false,
            write_target: None,
            write_feedback: BTreeMap::new(),
            editor: false,
            editing: None,
            one_based: false,
            byte_swap: false,
            low_word_first: false,
            verify: true,
            typed_write: true,
            preview_revision: 0,
            preview_target: None,
            preview: None,
            message: "Create a list, add points, then connect. Saved lists start inactive.".into(),
            recover_reads: false,
            recovery: Default::default(),
            recovery_message: None,
        };
        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(500))
                .await;
            if this
                .update(cx, |this, cx| {
                    if this.running || !this.samples.is_empty() {
                        this.refresh(cx);
                    }
                })
                .is_err()
            {
                break;
            }
        })
        .detach();
        view.load_list_fields(window, cx);
        view.refresh(cx);
        view
    }

    pub(super) fn drafts(&self) -> Vec<PointList> {
        self.drafts.clone()
    }

    pub(super) fn definitions(&self) -> &[PointList] {
        &self.drafts
    }

    pub(super) fn has_cell_edit(&self, cx: &App) -> bool {
        self.table.read(cx).delegate().editing.is_some()
    }

    pub(super) fn has_pending_write(&self) -> bool {
        self.writing
    }

    fn value(&self, key: &str, cx: &App) -> String {
        if key == "type" {
            return self
                .data_type
                .read(cx)
                .selected_value()
                .copied()
                .unwrap_or("")
                .to_string();
        }
        self.fields[key].read(cx).value().to_string()
    }
    fn set(&self, key: &str, value: String, window: &mut Window, cx: &mut Context<Self>) {
        if key == "type" {
            self.data_type.update(cx, |select, cx| {
                select.set_selected_index(
                    POINT_TYPES
                        .iter()
                        .position(|t| *t == value)
                        .map(|i| IndexPath::default().row(i)),
                    window,
                    cx,
                )
            });
            return;
        }
        self.fields[key].update(cx, |input, cx| input.set_value(value, window, cx));
    }

    pub(super) fn protocol(
        &mut self,
        protocol: ProtocolId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.protocol == protocol {
            return;
        }
        if self.has_cell_edit(cx) || self.has_pending_write() {
            self.message = "Finish the cell edit and wait for the pending write before changing protocols.".into();
            return;
        }
        self.stop(cx);
        self.protocol = protocol;
        self.selected = self.drafts.iter().position(|d| d.protocol == self.protocol);
        self.selected_points.clear();
        self.samples.clear();
        self.write_feedback.clear();
        self.trend.clear();
        self.editor = false;
        self.message = if self.selected.is_none() {
            format!("Create a point list for {}.", self.protocol)
        } else {
            "Saved definitions are inactive. Read once or start polling after connecting.".into()
        };
        self.load_list_fields(window, cx);
        self.refresh(cx);
    }

    pub(super) fn connection(&mut self, protocol: Option<ProtocolId>, cx: &mut Context<Self>) {
        self.write_feedback.clear();
        self.write_target = None;
        self.trend.clear();
        self.stop(cx);
        self.connected = protocol;
        self.refresh(cx);
    }

    pub(super) fn stop(&mut self, cx: &mut Context<Self>) {
        self.scope_revision = self.scope_revision.wrapping_add(1);
        self.trend.break_segment("Acquisition stopped; awaiting a new run");
        self.cancel.cancel();
        // Cancellation does not acknowledge an in-flight write or release its ownership.
        if !self.writing {
            self.run_id = None;
        }
        self.fresh.clear();
        self.running = false;
        self.preview = None;
        self.recovery = Default::default();
        self.recovery_message = None;
        self.message = if self.writing {
            "Cancellation requested; waiting for the write result. An in-flight write may already have reached the device; no retry."
        } else if self.has_cell_edit(cx) {
            "Acquisition stopped. Cell text is retained, but its scope changed; cancel and reopen the cell before applying."
        } else {
            "Inactive. Retained values are stale. Stop drains only the in-flight exchange."
        }.into();
        self.refresh(cx);
    }

    pub(super) fn failure(&mut self, message: &str, cx: &mut Context<Self>) {
        self.stop(cx);
        self.message = message.into();
        self.refresh(cx);
    }

    pub(super) fn read_recovery(&mut self, run_id: &str,
        status: rustman_iot_application::read_recovery::ReadRecoveryStatus,
        message: String, cx: &mut Context<Self>) {
        if self.run_id.as_deref() != Some(run_id) { return; }
        use rustman_iot_application::read_recovery::ReadRecoveryPhase;
        self.running = status.pending() || status.phase == ReadRecoveryPhase::Recovered;
        self.fresh.clear();
        self.trend.break_segment("Connection interrupted; waiting for fresh reads");
        self.recovery = status;
        self.recovery_message = Some(message);
        self.refresh(cx);
    }

    pub(super) fn read_connection(&mut self, run_id: &str, protocol: Option<ProtocolId>, cx: &mut Context<Self>) {
        if self.run_id.as_deref() != Some(run_id) { return; }
        self.scope_revision = self.scope_revision.wrapping_add(1);
        self.connected = protocol;
        self.fresh.clear();
        self.refresh(cx);
    }

    pub(super) fn result(
        &mut self,
        run_id: &str,
        list_id: &str,
        mut samples: BTreeMap<String, PointSample>,
        finished: bool,
        cx: &mut Context<Self>,
    ) {
        if self.run_id.as_deref() != Some(run_id)
            || self.selected.is_none_or(|i| self.drafts[i].id != list_id)
        {
            return;
        }
        for (id, sample) in &mut samples {
            if sample.error.is_none() {
                self.fresh.insert(id.clone());
            } else {
                self.fresh.remove(id);
                if sample.received_ms == 0 {
                    if let Some(previous) = self.samples.get(id) {
                        sample.raw = previous.raw.clone();
                        sample.decoded = previous.decoded.clone();
                        sample.received_ms = previous.received_ms;
                    }
                }
            }
            self.trend.observe(id, sample.received_ms,
                if sample.error.is_none() { sample.decoded.as_ref() } else { None });
        }
        self.samples.extend(samples);
        if finished {
            self.running = false;
            self.message =
                "Read finished. Received times are local, not device source timestamps.".into();
        }
        self.refresh(cx);
    }

    /// Returns whether this terminal result released the matching pending write.
    pub(super) fn write_result(&mut self, run_id: &str, message: &str, cx: &mut Context<Self>) -> bool {
        if !self.writing || self.run_id.as_deref() != Some(run_id) {
            return false;
        }
        self.writing = false;
        if let Some(target) = self.write_target.take() {
            self.write_feedback.insert(target, message.chars().take(512).collect());
            while self.write_feedback.len() > 256 { self.write_feedback.pop_first(); }
        }
        self.run_id = None;
        self.message = message.into();
        self.refresh(cx);
        true
    }

    fn load_list_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(i) = self.selected {
            self.set("list", self.drafts[i].name.clone(), window, cx);
            self.set(
                "interval",
                self.drafts[i].interval_ms.to_string(),
                window,
                cx,
            );
        } else {
            self.set("list", "Point list".into(), window, cx);
            self.set("interval", "1000".into(), window, cx);
        }
    }

    fn captured_list(&self, cx: &App) -> Result<PointList, String> {
        let i = self.selected.ok_or("Create a point list first")?;
        let mut draft = self.drafts[i].clone();
        draft.name = self.value("list", cx);
        draft.interval_ms = self
            .value("interval", cx)
            .parse()
            .map_err(|_| "Interval must be 100..60000 ms")?;
        rustman_iot_application::validate_point_lists(std::slice::from_ref(&draft))?;
        Ok(draft)
    }

    fn capture_list(&mut self, cx: &App) -> Result<(), String> {
        let draft = self.captured_list(cx)?;
        self.drafts[self.selected.expect("captured list is selected")] = draft;
        Ok(())
    }

    fn start(&mut self, repeat: bool, cx: &mut Context<Self>) {
        if self.has_cell_edit(cx) || self.has_pending_write() {
            self.message = "Finish the cell edit and wait for the pending write before starting acquisition.".into();
            cx.notify();
            return;
        }
        if self.connected.as_ref() != Some(&self.protocol) {
            self.failure("Connect to this protocol first", cx);
            return;
        }
        if let Err(e) = self.capture_list(cx) {
            self.failure(&e, cx);
            return;
        }
        self.stop(cx);
        let list = self.drafts[self.selected.unwrap()].clone();
        if !list.points.iter().any(|p| p.enabled) {
            self.failure("Enable at least one point", cx);
            return;
        }
        let run_id = uuid::Uuid::new_v4().to_string();
        self.cancel = Default::default();
        self.run_id = Some(run_id.clone());
        self.running = true;
        self.editor = false;
        self.message = rustman_iot_application::read_plan_message(&list);
        cx.emit(PointListEvent::Command(Box::new(
            IndustrialCommand::ReadPointList {
                list,
                run_id,
                repeat,
                cancel: self.cancel.clone(),
            },
        )));
        self.refresh(cx);
    }

    fn new_point(&self) -> Point {
        Point {
            target: match self.protocol {
                ProtocolId::SiemensS7 => "DB1.DBW0",
                ProtocolId::EthernetIp => "Counter",
                ProtocolId::OmronFins => "D0",
                ProtocolId::MitsubishiMc => "D0",
                _ => "holding:0",
            }
            .into(),
            data_type: if self.protocol == ProtocolId::EthernetIp {
                "dint"
            } else {
                "uint16"
            }
            .into(),
            ..Default::default()
        }
    }

    fn edit(&mut self, point: Option<Point>, window: &mut Window, cx: &mut Context<Self>) {
        let point = point.unwrap_or_else(|| self.new_point());
        self.editing = (!point.id.is_empty()).then_some(point.id.clone());
        for (key, value) in [
            ("name", point.name),
            ("target", point.target),
            ("count", point.count.to_string()),
            ("type", point.data_type),
            ("unit", point.unit.to_string()),
            ("scale", point.scale),
            ("offset", point.offset),
        ] {
            self.set(key, value, window, cx);
        }
        self.one_based = point.address_base == 1;
        self.byte_swap = point.byte_swap;
        self.low_word_first = point.word_order == "little";
        self.editor = true;
        self.preview = None;
        self.refresh(cx);
    }

    fn edited_point(&self, cx: &App) -> Result<Point, String> {
        let old = self.selected.and_then(|i| {
            self.drafts[i]
                .points
                .iter()
                .find(|p| Some(&p.id) == self.editing.as_ref())
        });
        let point = Point {
            id: self
                .editing
                .clone()
                .unwrap_or_else(|| uuid::Uuid::new_v4().to_string()),
            name: self.value("name", cx),
            enabled: old.is_none_or(|p| p.enabled),
            target: self.value("target", cx),
            count: self
                .value("count", cx)
                .parse()
                .map_err(|_| "Invalid count")?,
            data_type: self.value("type", cx),
            unit: self
                .value("unit", cx)
                .parse()
                .map_err(|_| "Unit must be 0..255")?,
            address_base: u8::from(self.one_based),
            byte_swap: self.byte_swap,
            word_order: if self.low_word_first { "little" } else { "big" }.into(),
            scale: self.value("scale", cx),
            offset: self.value("offset", cx),
        };
        point.read_request(&self.protocol)?;
        Ok(point)
    }

    fn apply_point(&mut self, cx: &mut Context<Self>) {
        let result = self.apply_authoring(cx);
        match result {
            Ok(()) => {
                self.trend.clear();
                self.editor = false;
                self.message = "Point applied. Save to persist this list.".into();
            }
            Err(e) => self.message = e,
        }
        self.refresh(cx);
    }

    fn sample_status(&self, p: &Point, now: u128) -> String {
        let sample = self.samples.get(&p.id);
        let interval = self.selected.map_or(1000, |i| self.drafts[i].interval_ms);
        if !p.enabled {
            "Disabled".into()
        } else if let Some(error) = sample.and_then(|s| s.error.as_ref()) {
            format!("Error / stale: {error}")
        } else if sample.is_none_or(|s| s.received_ms == 0) {
            "Never received".into()
        } else if !self.fresh.contains(&p.id) {
            "Inactive / stale".into()
        } else if self.running
            && sample.is_some_and(|s| {
                now.saturating_sub(s.received_ms)
                    > u128::from(interval.saturating_mul(2).max(1000))
            })
        {
            "Polling / stale".into()
        } else if self.running {
            "Polling".into()
        } else if self.run_id.is_some() {
            "Snapshot / not polling".into()
        } else {
            "Inactive / stale".into()
        }
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        self.selected_points.retain(|id| self.selected.is_some_and(|i| self.drafts[i].points.iter().any(|p| &p.id == id)));
        let query = self.search.read(cx).value().to_string();
        let rows = self.selected.map_or_else(Vec::new, |i| {
            self.drafts[i]
                .points
                .iter()
                .filter(|p| point_management::matches_query(p, &query))
                .map(|p| {
                    let sample = self.samples.get(&p.id);
                    let mut status = self.sample_status(p, now);
                    if let Some(feedback) = self.write_feedback.get(&(self.drafts[i].id.clone(), p.id.clone())) {
                        status.push_str(" | Last write: ");
                        status.push_str(feedback);
                    }
                    table::PointRow {
                        selected: self.selected_points.contains(&p.id),
                        point: p.clone(),
                        value: sample
                            .and_then(|s| s.decoded.as_ref())
                            .map_or_else(String::new, display_value),
                        raw: sample
                            .and_then(|s| s.raw.as_ref())
                            .map_or_else(String::new, display_value),
                        status,
                        received: sample.filter(|s| s.received_ms != 0).map_or_else(String::new, |s| s.received_ms.to_string()),
                    }
                })
                .collect()
        });
        self.table.update(cx, |table, cx| {
            table.delegate_mut().rows = rows;
            table.delegate_mut().busy = self.running || self.writing || self.editor || self.preview.is_some();
            cx.notify();
        });
        cx.notify();
    }
}

fn display_value(value: &DataValue) -> String {
    match value {
        DataValue::Unsigned(v) => v.to_string(),
        DataValue::Signed(v) => v.to_string(),
        DataValue::Float(v) => v.to_string(),
        DataValue::Boolean(v) => v.to_string(),
        DataValue::Text(v) => v.clone(),
        DataValue::List(v) => format!(
            "[{}]",
            v.iter().map(display_value).collect::<Vec<_>>().join(", ")
        ),
        _ => format!("{value:?}"),
    }
}

impl Drop for PointListsView {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

fn point_editor_height(viewport: Pixels) -> Pixels {
    px((f32::from(viewport) - 620.).clamp(100., 220.))
}
