use super::*;
mod exchange;
mod inline;
mod inspection;
mod management;
mod scope;
mod table;
mod values;
mod view;
pub(super) use exchange::MonitorExchangeScope;
use inline::MonitorCellEdit;
use scope::GroupAcknowledgement;
use rustman_iot_application::monitor_management::{self, MonitorEdit};
use table::{MonitorRow, MonitorTable};

use gpui_kit::component::{
    checkbox::Checkbox,
    input::Input,
    table::{Column, DataTable, TableDelegate},
    Disableable,
};
use rustman_iot_api::{DataValue, OpcUaMonitorGroup, OperationKind, OperationRequest};
use std::collections::{BTreeMap, BTreeSet};

use crate::gui::session::monitoring::MonitorDraft;

pub(super) enum MonitorEvent {
    Import,
    Paste,
    Delete(MonitorEdit),
    Export(crate::gui::industrial::definition_exchange::PointTableFormat),
    ExportValues,
    BatchWrite,
    Recovery(bool),
    Execute(OperationRequest),
    Save,
}

pub(super) struct OpcUaMonitorView {
    scope_revision: u64,
    trend: super::industrial_trend::IndustrialTrend,
    recovery: rustman_iot_application::MonitorRecoveryStatus,
    recovery_message: String,
    recovery_cancel_requested: bool,
    group_errors: BTreeMap<String, String>,
    fresh: BTreeSet<(String, String)>,
    snapshots: BTreeSet<(String, String)>,
    drafts: Vec<MonitorDraft>,
    selected: Option<usize>,
    selected_nodes: BTreeSet<String>,
    search: Entity<InputState>,
    name: Entity<InputState>,
    node: Entity<InputState>,
    publishing: Entity<InputState>,
    sampling: Entity<InputState>,
    queue: Entity<InputState>,
    deadband: Entity<InputState>,
    table: Entity<TableState<MonitorTable>>,
    cell_edit: Option<MonitorCellEdit>,
    active: BTreeSet<String>,
    acknowledged: BTreeMap<String, GroupAcknowledgement>,
    samples: BTreeMap<(String, String), BTreeMap<String, DataValue>>,
    browser: Vec<BTreeMap<String, DataValue>>,
    browser_selection: BTreeSet<String>,
    browsing: bool,
    browse_target: String,
    browse_more: bool,
    browse_append: bool,
    connected: bool,
    busy: bool,
    settings_open: bool,
    generation: Option<u64>,
    message: String,
}

impl EventEmitter<MonitorEvent> for OpcUaMonitorView {}

fn field(
    value: impl Into<SharedString>,
    window: &mut Window,
    cx: &mut Context<OpcUaMonitorView>,
) -> Entity<InputState> {
    cx.new(|cx| InputState::new(window, cx).default_value(value))
}

impl OpcUaMonitorView {
    pub(super) fn new(
        drafts: Vec<MonitorDraft>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let selected = (!drafts.is_empty()).then_some(0);
        let fallback = OpcUaMonitorGroup::default();
        let first = drafts.first().map_or(&fallback, |d| &d.config);
        let search = cx.new(|cx| InputState::new(window, cx).localized_placeholder("Search nodes", window, cx));
        cx.subscribe(&search, |this, _, event, cx| {
            if matches!(event, gpui_kit::component::input::InputEvent::Change)
                && !this.block_cell_action(cx)
            {
                this.refresh(cx);
            }
        })
        .detach();
        let owner = cx.entity().downgrade();
        let mut view = Self {
            scope_revision: 0,
            recovery: Default::default(),
            recovery_message: String::new(),
            recovery_cancel_requested: false,
            group_errors: BTreeMap::new(),
            fresh: BTreeSet::new(),
            snapshots: BTreeSet::new(),
            name: field(first.name.clone(), window, cx),
            node: field("i=84", window, cx),
            publishing: field(first.publishing_ms.to_string(), window, cx),
            sampling: field(first.sampling_ms.to_string(), window, cx),
            queue: field(first.queue_size.to_string(), window, cx),
            deadband: field(first.absolute_deadband.clone(), window, cx),
            table: cx.new(|cx| {
                TableState::new(
                    MonitorTable {
                        owner,
                        rows: Vec::new(),
                        busy: false,
                        editing: None,
                        editable: false,
                    },
                    window,
                    cx,
                )
            }),
            drafts,
            cell_edit: None,
            selected,
            selected_nodes: BTreeSet::new(),
            search,
            trend: Default::default(),
            active: BTreeSet::new(),
            acknowledged: BTreeMap::new(),
            samples: BTreeMap::new(),
            browser: Vec::new(),
            browser_selection: BTreeSet::new(),
            browsing: false,
            browse_target: String::new(),
            browse_more: false,
            browse_append: false,
            connected: false,
            busy: false,
            settings_open: false,
            generation: None,
            message:
                "Saved groups start inactive. Values are latest samples, not an event history."
                    .into(),
        };
        view.refresh(cx);
        view
    }

    pub(super) fn drafts(&self) -> Vec<MonitorDraft> {
        self.drafts.clone()
    }

    pub(in crate::gui::views::app_view) fn has_cell_edit(&self) -> bool {
        self.cell_edit.is_some()
    }

    pub(super) fn connection(&mut self, connected: bool, cx: &mut Context<Self>) {
        self.scope_revision = self.scope_revision.wrapping_add(1);
        self.trend.clear();
        self.fresh.clear();
        self.snapshots.clear();
        self.generation = None;
        self.connected = connected;
        self.busy = false;
        self.active.clear();
        self.acknowledged.clear();
        self.message = if connected {
            "Connected. Retained values are stale; read or subscribe explicitly."
        } else {
            "Disconnected. Retained values are stale; groups are inactive."
        }.into();
        self.refresh(cx);
    }

    pub(super) fn failure(&mut self, message: &str, cx: &mut Context<Self>) {
        self.recovery_cancel_requested = false;
        self.busy = false;
        self.message = message.into();
        self.refresh(cx);
    }

    pub(super) fn session(&mut self, generation: u64) {
        self.acknowledged.clear();
        self.fresh.clear();
        self.snapshots.clear();
        self.scope_revision = self.scope_revision.wrapping_add(1);
        self.trend
            .break_segment("New session; awaiting fresh monitored values");
        self.generation = Some(generation);
    }

    pub(super) fn recovery(
        &mut self,
        status: rustman_iot_application::MonitorRecoveryStatus,
        message: String,
        cx: &mut Context<Self>,
    ) {
        self.scope_revision = self.scope_revision.wrapping_add(1);
        self.recovery_cancel_requested = false;
        self.recovery = status;
        self.recovery_message = message;
        self.busy = false;
        self.refresh(cx);
    }

    fn request_recovery(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.block_cell_action(cx) {
            return;
        }
        self.scope_revision = self.scope_revision.wrapping_add(1);
        if !enabled && self.recovering() {
            self.recovery_cancel_requested = true;
            self.recovery_message =
                "Cancel requested; draining the current bounded exchange before cleanup.".into();
        }
        cx.emit(MonitorEvent::Recovery(enabled));
        cx.notify();
    }

    fn recovering(&self) -> bool {
        matches!(
            self.recovery.phase,
            rustman_iot_application::MonitorRecoveryPhase::Waiting { .. }
                | rustman_iot_application::MonitorRecoveryPhase::Restoring
        )
    }

    pub(super) fn group_failed(&mut self, name: String, message: String, cx: &mut Context<Self>) {
        self.scope_revision = self.scope_revision.wrapping_add(1);
        if self.current().is_some_and(|d| d.config.name == name) {
            self.trend.break_segment("Monitoring failed");
        }
        self.active.remove(&name);
        self.acknowledged.remove(&name);
        self.fresh.retain(|(group, _)| group != &name);
        self.snapshots.retain(|(group, _)| group != &name);
        self.group_errors.insert(name, message);
        self.refresh(cx);
    }

    pub(super) fn accepts(&self, generation: Option<u64>) -> bool {
        accepts_generation(self.generation, generation)
    }

    pub(super) fn result(&mut self, value: &DataValue, cx: &mut Context<Self>) {
        self.busy = false;
        if let DataValue::List(rows) = value {
            self.message = format!(
                "Read completed for {} nodes. Check per-node status; this is a one-shot snapshot.",
                rows.len()
            );
            let Some(group) = self.current().map(|d| d.config.name.clone()) else {
                return;
            };
            for row in rows {
                if let DataValue::Object(row) = row {
                    if let Some(DataValue::Text(node)) = row.get("node_id") {
                        let key = (group.clone(), node.clone());
                        let mut sample = row.clone();
                        if sample.contains_key("value") {
                            let received = std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)
                                .unwrap_or_default()
                                .as_millis();
                            sample.insert(
                                "received_unix_ms".into(),
                                DataValue::Unsigned(received as u64),
                            );
                            self.snapshots.insert(key.clone());
                        } else {
                            self.snapshots.remove(&key);
                            sample = retain_stale_sample(self.samples.get(&key), &sample);
                        }
                        self.samples.insert(key, sample);
                    }
                }
            }
        }
        if let DataValue::Object(object) = value {
            if let Some(DataValue::List(rows)) = object.get("references") {
                if !self.browse_append {
                    self.browser.clear();
                    self.browser_selection.clear();
                }
                self.browser.extend(rows.iter().filter_map(|r| {
                    if let DataValue::Object(r) = r {
                        Some(r.clone())
                    } else {
                        None
                    }
                }));
                self.browser.truncate(4096);
                self.browse_more = object.get("truncated") == Some(&DataValue::Boolean(true))
                    && self.browser.len() < 4096;
                // A late browse result must not replace an unfinished definition cell.
                self.browsing = !self.has_cell_edit();
                self.message = if object.get("truncated") == Some(&DataValue::Boolean(true)) {
                    "More references available. Use Load more (maximum 4096 displayed).".into()
                } else {
                    "Select variables to add; use Open on objects to browse their children.".into()
                };
            }
            if let Some(DataValue::Text(name)) = object.get("group") {
                self.scope_revision = self.scope_revision.wrapping_add(1);
                self.group_errors.remove(name);
                self.active.insert(name.clone());
                self.acknowledged.insert(name.clone(), GroupAcknowledgement::from_response(object));
                self.message = format!(
                    "Group {name}: server publishing interval {} ms. Check per-node status.",
                    text_value(object.get("revised_publishing_ms"))
                );
                if let Some(items) = object.get("items") {
                    self.values(items, cx);
                }
            }
        }
        self.refresh(cx);
    }

    pub(super) fn values(&mut self, value: &DataValue, cx: &mut Context<Self>) {
        if let DataValue::List(rows) = value {
            for row in rows {
                if let DataValue::Object(row) = row {
                    if let (Some(DataValue::Text(group)), Some(DataValue::Text(node))) =
                        (row.get("group"), row.get("node_id"))
                    {
                        if self.active.contains(group) {
                            let enabled = self
                                .drafts
                                .iter()
                                .find(|draft| draft.config.name == *group)
                                .is_some_and(|draft| {
                                    draft.config.nodes.contains(node)
                                        && !draft.disabled.contains(node)
                                });
                            self.trend.observe_monitored(group, node, row, enabled);
                            let key = (group.clone(), node.clone());
                            if row.contains_key("received_unix_ms") {
                                self.fresh.insert(key.clone());
                                self.snapshots.remove(&key);
                            } else {
                                self.fresh.remove(&key);
                            }
                            let row = retain_stale_sample(self.samples.get(&key), row);
                            self.samples.insert(key, row);
                        }
                    }
                }
            }
        }
        self.refresh(cx);
    }

    fn capture(&mut self, cx: &Context<Self>) -> Result<(), String> {
        self.ensure_cell_finished()?;
        let Some(selected) = self.selected else {
            return Ok(());
        };
        let previous = &self.drafts[selected].config;
        let name = self.name.read(cx).value().trim().to_string();
        if name.is_empty() || name.len() > 64 {
            return Err("Group name requires 1-64 bytes".into());
        }
        if self.active.contains(&previous.name) && name != previous.name {
            return Err("Stop the group before renaming it".into());
        }
        if self
            .drafts
            .iter()
            .enumerate()
            .any(|(i, d)| Some(i) != self.selected && d.config.name == name)
        {
            return Err("Group name already exists".into());
        }
        let publishing_ms = self
            .publishing
            .read(cx)
            .value()
            .parse::<u64>()
            .map_err(|_| "Invalid publishing interval")?;
        let sampling_ms = self
            .sampling
            .read(cx)
            .value()
            .parse::<u64>()
            .map_err(|_| "Invalid sampling interval")?;
        let queue_size = self
            .queue
            .read(cx)
            .value()
            .parse::<u32>()
            .map_err(|_| "Invalid queue size")?;
        if !(100..=60_000).contains(&publishing_ms)
            || !(100..=60_000).contains(&sampling_ms)
            || !(1..=32).contains(&queue_size)
        {
            return Err("Intervals must be 100-60000 ms; queue size must be 1-32".into());
        }
        let deadband = self.deadband.read(cx).value().trim().to_string();
        if deadband.len() > 64
            || (!deadband.is_empty()
                && deadband
                    .parse::<f64>()
                    .map_or(true, |v| !v.is_finite() || v < 0.0))
        {
            return Err("Absolute deadband must be a nonnegative finite number".into());
        }
        let mut drafts = self.drafts.clone();
        let config = &mut drafts[selected].config;
        config.absolute_deadband = deadband;
        config.name = name;
        config.publishing_ms = publishing_ms;
        config.sampling_ms = sampling_ms;
        config.queue_size = queue_size;
        rustman_iot_application::monitor_definitions::validate_monitor_drafts(&drafts)?;
        self.drafts = drafts;
        Ok(())
    }

    fn select(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.block_cell_action(cx) {
            return;
        }
        if !self.recovering() {
            if let Err(e) = self.capture(cx) {
                self.failure(&e, cx);
                return;
            }
        }
        self.load_group(index, window, cx);
    }

    pub(super) fn open_named_group(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        match self.drafts.iter().position(|draft| draft.config.name == name) {
            Some(index) => self.select(index, window, cx),
            None => self.failure("Monitoring group no longer exists", cx),
        }
    }

    fn load_group(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.block_cell_action(cx) {
            return;
        }
        self.scope_revision = self.scope_revision.wrapping_add(1);
        self.selected = Some(index);
        self.selected_nodes.clear();
        self.trend.clear();
        let config = &self.drafts[index].config;
        for (input, value) in [
            (&self.name, config.name.clone()),
            (&self.publishing, config.publishing_ms.to_string()),
            (&self.sampling, config.sampling_ms.to_string()),
            (&self.queue, config.queue_size.to_string()),
            (&self.deadband, config.absolute_deadband.clone()),
        ] {
            input.update(cx, |input, cx| input.set_value(value, window, cx));
        }
        self.browsing = false;
        self.message = if self.active.contains(&config.name) {
            format!(
                "Group {} is active. Values refresh automatically.",
                config.name
            )
        } else {
            format!(
                "Group {} is inactive. Subscribe explicitly to receive live values.",
                config.name
            )
        };
        self.refresh(cx);
    }

    fn add_nodes(&mut self, nodes: Vec<String>, cx: &mut Context<Self>) {
        if self.block_cell_action(cx) {
            return;
        }
        let Some(selected) = self.selected else {
            return;
        };
        let draft = &mut self.drafts[selected];
        let mut wanted = draft.config.nodes.clone();
        for n in nodes {
            let n = n.trim().to_string();
            if !n.is_empty() && n.len() <= 512 && !wanted.contains(&n) {
                wanted.push(n);
            }
        }
        if wanted.len() > 64 {
            self.failure("At most 64 nodes per group", cx);
            return;
        }
        draft.config.nodes = wanted;
        self.browsing = false;
        self.refresh(cx);
    }

    fn execute(&mut self, operation: OperationKind, cx: &mut Context<Self>) {
        if self.block_cell_action(cx) {
            return;
        }
        self.scope_revision = self.scope_revision.wrapping_add(1);
        if operation != OperationKind::Unsubscribe {
            if let Err(e) = self.capture(cx) {
                self.failure(&e, cx);
                return;
            }
        }
        let Some(draft) = self.current() else {
            return;
        };
        let mut config = draft.config.clone();
        config.nodes.retain(|n| !draft.disabled.contains(n));
        if operation != OperationKind::Unsubscribe {
            if let Err(e) = config.validate() {
                self.failure(&e, cx);
                return;
            }
        }
        if operation == OperationKind::Unsubscribe {
            self.message = format!("Stopping {}...", config.name);
        }
        self.fresh.retain(|(group, _)| group != &config.name);
        self.snapshots.retain(|(group, _)| group != &config.name);
        self.busy = true;
        cx.emit(MonitorEvent::Execute(config.request(operation)));
        self.refresh(cx);
    }

    pub(super) fn stopped(&mut self, name: &str, cx: &mut Context<Self>) {
        self.scope_revision = self.scope_revision.wrapping_add(1);
        if self.current().is_some_and(|d| d.config.name == name) {
            self.trend.break_segment("Group stopped");
        }
        self.fresh.retain(|(group, _)| group != name);
        self.snapshots.retain(|(group, _)| group != name);
        self.group_errors.remove(name);
        self.active.remove(name);
        self.acknowledged.remove(name);
        self.busy = false;
        self.message = format!("Group {name} stopped; retained samples are stale.");
        self.refresh(cx);
    }

    fn browse(&mut self, target: String, cx: &mut Context<Self>) {
        if self.block_cell_action(cx) {
            return;
        }
        self.scope_revision = self.scope_revision.wrapping_add(1);
        self.busy = true;
        self.browse_append = false;
        self.browse_target = target.clone();
        cx.emit(MonitorEvent::Execute(OperationRequest {
            operation: OperationKind::Discover,
            target,
            quantity: None,
            value: None,
            options: BTreeMap::new(),
        }));
        self.refresh(cx);
    }

    fn sample_status(&self, draft: &MonitorDraft, node: &String) -> String {
        let sample = self.samples.get(&(draft.config.name.clone(), node.clone()));
        let value = |key| sample.map_or(String::new(), |s| text_value(s.get(key)));
        let enabled = !draft.disabled.contains(node);
        if !enabled {
            "Disabled".into()
        } else if let Some(error) = self.group_errors.get(&draft.config.name) {
            format!("Recovery failed: {error}")
        } else if self
            .snapshots
            .contains(&(draft.config.name.clone(), node.clone()))
        {
            format!("{} (snapshot / read once)", value("status"))
        } else if sample.is_none_or(|s| !s.contains_key("received_unix_ms")) {
            format!("{} (never received)", value("status"))
        } else if !self.active.contains(&draft.config.name) {
            format!("{} (inactive / retained)", value("status"))
        } else if !self
            .fresh
            .contains(&(draft.config.name.clone(), node.clone()))
        {
            format!("{} (awaiting fresh sample / stale)", value("status"))
        } else {
            value("status")
        }
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.acknowledged.retain(|group, _| self.active.contains(group)
            && self.drafts.iter().any(|draft| &draft.config.name == group));
        self.samples.retain(|(group, node), _| {
            self.drafts
                .iter()
                .any(|d| d.config.name == *group && d.config.nodes.contains(node))
        });
        self.fresh.retain(|key| self.samples.contains_key(key));
        self.snapshots.retain(|key| self.samples.contains_key(key));
        let Some(draft) = self.current() else {
            self.table.update(cx, |table, cx| {
                table.delegate_mut().rows.clear();
                cx.notify();
            });
            cx.notify();
            return;
        };
        let query = self.search.read(cx).value().to_lowercase();
        let rows = if self.browsing {
            self.browser
                .iter()
                .map(|row| {
                    let node = text_value(row.get("node_id"));
                    let class = text_value(row.get("node_class"));
                    MonitorRow {
                        selected: false,
                        checked: self.browser_selection.contains(&node),
                        node,
                        title: text_value(row.get("display_name")),
                        value: class.clone(),
                        status: String::new(),
                        timestamp: String::new(),
                        parameters: String::new(),
                        data_type: String::new(),
                        received: String::new(),
                        selectable: class == "Variable"
                            && row.get("local") == Some(&DataValue::Boolean(true)),
                        navigable: row.get("local") == Some(&DataValue::Boolean(true)),
                        browser: true,
                    }
                })
                .collect()
        } else {
            draft
                .config
                .nodes
                .iter()
                .filter(|node| {
                    node.to_lowercase().contains(&query)
                        || self
                            .cell_edit
                            .as_ref()
                            .is_some_and(|edit| &edit.node == *node)
                })
                .map(|node| {
                    let sample = self.samples.get(&(draft.config.name.clone(), node.clone()));
                    let value = |key| sample.map_or(String::new(), |s| text_value(s.get(key)));
                    let enabled = !draft.disabled.contains(node);
                    let status = self.sample_status(draft, node);
                    MonitorRow {
                        selected: self.selected_nodes.contains(node),
                        checked: enabled,
                        node: node.clone(),
                        title: node.clone(),
                        value: value("value"),
                        status,
                        timestamp: value("source_timestamp"),
                        received: value("received_unix_ms"),
                        data_type: value("data_type"),
                        selectable: true,
                        navigable: !self.exchange_blocked(),
                        parameters: format!(
                            "{} ms / queue {}",
                            value("revised_sampling_ms"),
                            value("revised_queue_size")
                        ),
                        browser: false,
                    }
                })
                .collect()
        };
        let editable = !self.node_edit_blocked() && !self.has_cell_edit();
        let editing = self
            .cell_edit
            .as_ref()
            .map(|edit| (edit.node.clone(), edit.editor.clone()));
        self.table.update(cx, |table, cx| {
            table.delegate_mut().rows = rows;
            table.delegate_mut().busy = self.busy || self.recovering() || self.has_cell_edit();
            table.delegate_mut().editable = editable;
            table.delegate_mut().editing = editing;
            cx.notify();
        });
        cx.notify();
    }
}

fn text_value(value: Option<&DataValue>) -> String {
    match value {
        None | Some(DataValue::Null) => String::new(),
        Some(DataValue::Text(s)) => s.clone(),
        Some(value) => crate::gui::industrial::display_data_value(value).to_string(),
    }
}

fn accepts_generation(current: Option<u64>, incoming: Option<u64>) -> bool {
    current.is_some() && current == incoming
}

fn retain_stale_sample(
    previous: Option<&BTreeMap<String, DataValue>>,
    incoming: &BTreeMap<String, DataValue>,
) -> BTreeMap<String, DataValue> {
    let mut row = incoming.clone();
    if !row.contains_key("received_unix_ms") {
        if let Some(previous) = previous {
            for key in [
                "value",
                "source_timestamp",
                "server_timestamp",
                "received_unix_ms",
                "data_type",
                "dimensions",
                "unsupported",
                "truncated",
            ] {
                if let Some(value) = previous.get(key) {
                    row.insert(key.into(), value.clone());
                }
            }
        }
    }
    row
}

pub(super) fn validate_node_ids(nodes: &[String]) -> Result<(), String> {
    let mut unique = BTreeSet::new();
    for (index, node) in nodes.iter().enumerate() {
        let key = inline::node_id_key(node).map_err(|e| format!("Node {}: {e}", index + 1))?;
        if !unique.insert(key) {
            return Err(format!("Node {} duplicates another NodeId", index + 1));
        }
    }
    Ok(())
}
