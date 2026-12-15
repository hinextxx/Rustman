use super::*;
use crate::gui::industrial::snmp_service::{self as runtime, Command, Event, Outcome, Request};
use rustman_iot_api::snmp::service::{SnmpAgentDefinition, SnmpAgentStart};
use rustman_iot_application::{snmp_service as policy, snmp_value as values};
use std::collections::BTreeMap;
use tokio_util::sync::CancellationToken;
mod render;
mod table;

pub(super) struct SnmpServiceView {
    definition: SnmpAgentDefinition,
    fields: BTreeMap<&'static str, Entity<InputState>>,
    table: Entity<TableState<table::Points>>,
    runtime: runtime::Handle,
    active: Option<rustman_iot_api::SimulatorInfo>,
    pending: Option<String>,
    cancel: CancellationToken,
    allow_network: bool,
    message: String,
}
pub(super) struct Save;
impl EventEmitter<Save> for SnmpServiceView {}

impl SnmpServiceView {
    pub(super) fn new(
        definition: Option<SnmpAgentDefinition>,
        runtime: runtime::Handle,
        mut events: tokio::sync::mpsc::Receiver<Event>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let definition = definition.unwrap_or_else(policy::empty_agent);
        let fields = [
            ("bind", definition.bind.to_string()),
            ("subtree", definition.subtree.clone()),
            ("community", String::new()),
        ]
        .into_iter()
        .map(|(key, value)| {
            (
                key,
                cx.new(|cx| {
                    InputState::new(window, cx)
                        .default_value(value)
                        .masked(key == "community")
                }),
            )
        })
        .collect();
        let owner = cx.entity().downgrade();
        let table = cx.new(|cx| {
            TableState::new(
                table::Points {
                    owner,
                    rows: definition.points.clone(),
                    live: Vec::new(),
                    editing: None,
                },
                window,
                cx,
            )
        });
        cx.spawn(async move |view, cx| {
            while let Some(event) = events.recv().await {
                if view
                    .update(cx, |view, cx| view.complete(event, cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        Self {definition,fields,table,runtime,active:None,pending:None,cancel:CancellationToken::new(),allow_network:false,
            message:"Stopped. Saved seeds are independent of runtime values; no listener starts automatically.".into()}
    }

    fn capture(&self, cx: &App) -> Result<SnmpAgentDefinition, String> {
        let mut definition = self.definition.clone();
        definition.bind = self.fields["bind"]
            .read(cx)
            .value()
            .trim()
            .parse()
            .map_err(|_| "Use a literal IP:port bind address")?;
        definition.subtree = self.fields["subtree"].read(cx).value().trim().into();
        definition.validate()?;
        Ok(definition)
    }
    pub(super) fn saved_definition(&self, cx: &App) -> Option<SnmpAgentDefinition> {
        let definition = self.capture(cx).unwrap_or_else(|_| self.definition.clone());
        (definition != policy::empty_agent()).then_some(definition)
    }
    pub(super) fn editing(&self, cx: &App) -> bool {
        self.table.read(cx).delegate().editing.is_some()
    }
    pub(super) fn validate_draft(&self, cx: &App) -> Result<(), String> {
        self.capture(cx).map(|_| ())
    }

    fn send(&mut self, command: Command, cx: &mut Context<Self>) -> Result<(), String> {
        if self.pending.is_some() {
            return Err("SNMP service operation is pending".into());
        }
        let id = uuid::Uuid::new_v4().to_string();
        self.cancel = CancellationToken::new();
        self.runtime.send(Request {
            id: id.clone(),
            command,
            cancel: self.cancel.clone(),
        })?;
        self.pending = Some(id);
        self.message = "Operation pending. No automatic retry will be sent.".into();
        cx.notify();
        Ok(())
    }
    fn toggle(&mut self, cx: &mut Context<Self>) {
        if self.pending.is_some() {
            self.cancel.cancel();
            self.message = "Cancel requested; waiting for service-owner cleanup.".into();
        } else {
            let result = if self.active.is_some() {
                self.send(Command::Stop, cx)
            } else {
                self.capture(cx).and_then(|definition| {
                    let config = SnmpAgentStart {
                        definition: definition.clone(),
                        community: self.fields["community"].read(cx).value().to_string(),
                        allow_network: self.allow_network,
                    };
                    config.validate()?;
                    self.definition = definition;
                    self.send(Command::Start(config), cx)
                })
            };
            if let Err(error) = result {
                self.message = error;
            }
        }
        cx.notify();
    }
    fn complete(&mut self, event: Event, cx: &mut Context<Self>) {
        if self.pending.as_deref() != Some(&event.id) {
            return;
        }
        self.pending = None;
        match event.result {
            Ok(Outcome::Running { info, points }) => {
                self.message=format!("Listening on {}. {} local values; remote access is read only. No notification is sent by local updates.",info.endpoint.authority(),points.len());
                self.active = Some(info);
                self.table.update(cx, |table, cx| {
                    table.delegate_mut().live = points;
                    table.refresh(cx);
                });
            }
            Ok(Outcome::Stopped) => {
                self.active = None;
                self.message =
                    "Stopped and cleanup acknowledged. Saved seeds are unchanged.".into();
                self.table.update(cx, |table, cx| {
                    table.delegate_mut().live.clear();
                    table.refresh(cx);
                });
            }
            Err(error) => {
                self.active = None;
                self.message =
                    format!("{error}. No operation was replayed; start again explicitly.");
                self.table.update(cx, |table, cx| {
                    table.delegate_mut().live.clear();
                    table.refresh(cx);
                });
            }
        }
        cx.notify();
    }
    fn apply_definition(&mut self, definition: SnmpAgentDefinition, cx: &mut Context<Self>) {
        self.definition = definition;
        self.table.update(cx, |table, cx| {
            table.delegate_mut().rows = self.definition.points.clone();
            table.delegate_mut().editing = None;
            table.refresh(cx);
        });
        self.message = "Definition changed in the draft; Save explicitly to persist.".into();
        cx.notify();
    }
    fn add(&mut self, cx: &mut Context<Self>) {
        match self
            .capture(cx)
            .and_then(|definition| policy::add_agent_point(&definition))
        {
            Ok(definition) => self.apply_definition(definition, cx),
            Err(error) => {
                self.message = error;
                cx.notify();
            }
        }
    }
    fn delete(&mut self, oid: &str, cx: &mut Context<Self>) {
        if self.active.is_some() || self.pending.is_some() || self.editing(cx) {
            return;
        }
        let mut definition = self.definition.clone();
        definition.points.retain(|point| point.oid != oid);
        self.apply_definition(definition, cx);
    }
    fn cancel_cell(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.table.update(cx, |table, cx| {
            table.delegate_mut().editing = None;
            table.refresh(cx);
        });
        self.table.read(cx).focus_handle(cx).focus(window, cx);
        cx.notify();
    }
    fn edit(
        &mut self,
        oid: String,
        field: &'static str,
        value: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.pending.is_some() || self.editing(cx) || (field == "live") != self.active.is_some()
        {
            return;
        }
        let choices = if field == "kind" {
            values::VALUE_KINDS
                .iter()
                .map(|s| (*s).to_string())
                .collect()
        } else {
            Vec::new()
        };
        let owner = cx.entity().downgrade();
        let cancel_owner = owner.clone();
        let point_oid = oid.clone();
        let generation = self.active.as_ref().map(|info| info.id.clone());
        let editor = cx.new(|cx| {
            point_cell::PointCellEditor::new(
                value,
                choices,
                if field == "live" {
                    "Apply one local runtime update; saved seed is unchanged"
                } else if field == "kind" {
                    "Change type and reset seed in draft; Save to persist"
                } else {
                    "Apply definition to draft; Save to persist"
                },
                move |value, window, cx| {
                    owner
                        .update(cx, |this, cx| {
                            if this.pending.is_some()
                                || this.active.as_ref().map(|info| info.id.clone()) != generation
                            {
                                return Err(
                                    "Service state changed; cancel and reopen the cell".into()
                                );
                            }
                            if field == "live" {
                                let point = this
                                    .definition
                                    .points
                                    .iter()
                                    .find(|p| p.oid == point_oid)
                                    .ok_or("Point definition changed")?;
                                let value =
                                    values::parse_value(values::value_kind(&point.value), value)?;
                                this.send(
                                    Command::Update {
                                        oid: point_oid.clone(),
                                        value,
                                    },
                                    cx,
                                )?;
                            } else {
                                let next = policy::edit_agent_point(
                                    &this.capture(cx)?,
                                    &point_oid,
                                    field,
                                    value,
                                )?;
                                this.apply_definition(next, cx);
                            }
                            this.cancel_cell(window, cx);
                            Ok(())
                        })
                        .unwrap_or_else(|_| Err("Service workspace closed".into()))
                },
                move |window, cx| {
                    let _ = cancel_owner.update(cx, |this, cx| this.cancel_cell(window, cx));
                },
                window,
                cx,
            )
        });
        self.table.update(cx, |table, cx| {
            let row = table
                .delegate()
                .rows
                .iter()
                .position(|point| point.oid == oid);
            let column = ["oid", "name", "kind", "seed", "live"]
                .iter()
                .position(|key| *key == field)
                .unwrap_or(0);
            table.delegate_mut().editing = Some((oid, field, editor));
            table.refresh(cx);
            table.scroll_to_col(column, cx);
            if let Some(row) = row {
                table.scroll_to_row(row, cx);
            }
        });
        cx.notify();
    }
}
impl Drop for SnmpServiceView {
    fn drop(&mut self) {
        self.cancel.cancel();
        self.runtime.stop();
    }
}
