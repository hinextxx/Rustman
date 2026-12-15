use super::*;
use crate::gui::industrial::snmp_receiver::{self as runtime, Command, Event, Outcome, Request};
use rustman_iot_api::snmp::notification::{
    SnmpNotificationSnapshot, SnmpReceiverDefinition, SnmpReceiverStart,
};
use std::collections::BTreeMap;
use tokio_util::sync::CancellationToken;
mod render;
mod table;

pub(super) struct SnmpReceiverView {
    definition: SnmpReceiverDefinition,
    fields: BTreeMap<&'static str, Entity<InputState>>,
    table: Entity<TableState<table::Notifications>>,
    runtime: runtime::Handle,
    active: Option<runtime::ReceiverInfo>,
    pending: Option<String>,
    refreshing: bool,
    cancel: CancellationToken,
    allow_network: bool,
    snapshot: Option<SnmpNotificationSnapshot>,
    message: String,
}
pub(super) enum ViewEvent {
    Save,
    Inspect(String),
}
impl EventEmitter<ViewEvent> for SnmpReceiverView {}

impl SnmpReceiverView {
    pub(super) fn new(
        definition: Option<SnmpReceiverDefinition>,
        runtime: runtime::Handle,
        mut events: tokio::sync::mpsc::Receiver<Event>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let definition = definition.unwrap_or(SnmpReceiverDefinition {
            bind: std::net::SocketAddr::from(([127, 0, 0, 1], 1162)),
            allowed_sources: vec![std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST)],
        });
        let fields = [
            ("bind", definition.bind.to_string()),
            (
                "sources",
                definition
                    .allowed_sources
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(", "),
            ),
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
                table::Notifications {
                    owner,
                    rows: Vec::new(),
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
        cx.spawn(async move |view, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(500))
                .await;
            if view
                .update(cx, |view, cx| {
                    if view.active.is_some()
                        && view.pending.is_none()
                        && view
                            .snapshot
                            .as_ref()
                            .is_some_and(|snapshot| snapshot.running)
                    {
                        if let Err(error) = view.send(Command::Refresh, cx) {
                            view.message = error;
                            view.active = None;
                            cx.notify();
                        }
                    }
                })
                .is_err()
            {
                break;
            }
        })
        .detach();
        Self {
            definition,
            fields,
            table,
            runtime,
            active: None,
            pending: None,
            refreshing: false,
            cancel: CancellationToken::new(),
            allow_network: false,
            snapshot: None,
            message: "Stopped. No notification receiver starts automatically.".into(),
        }
    }
    pub(super) fn capture(&self, cx: &App) -> Result<SnmpReceiverDefinition, String> {
        let bind = self.fields["bind"]
            .read(cx)
            .value()
            .trim()
            .parse()
            .map_err(|_| "Use a literal IP:port bind address")?;
        let sources = self.fields["sources"].read(cx).value();
        if sources.len() > 1024 {
            return Err("Source allowlist input exceeds 1 KiB".into());
        }
        let allowed_sources = sources
            .split(|c: char| c == ',' || c.is_whitespace())
            .filter(|s| !s.is_empty())
            .map(|text| {
                text.parse()
                    .map_err(|_| "Use explicit source IPs, not hostnames or CIDR ranges".into())
            })
            .collect::<Result<_, String>>()?;
        let definition = SnmpReceiverDefinition {
            bind,
            allowed_sources,
        };
        definition.validate()?;
        Ok(definition)
    }
    pub(super) fn saved_definition(&self, cx: &App) -> Option<SnmpReceiverDefinition> {
        Some(self.capture(cx).unwrap_or_else(|_| self.definition.clone()))
    }
    fn send(&mut self, command: Command, cx: &mut Context<Self>) -> Result<(), String> {
        if self.pending.is_some() {
            return Err("Notification receiver operation pending".into());
        }
        let id = uuid::Uuid::new_v4().to_string();
        let refreshing = matches!(command, Command::Refresh);
        self.cancel = CancellationToken::new();
        self.runtime.send(Request {
            id: id.clone(),
            command,
            cancel: self.cancel.clone(),
        })?;
        self.pending = Some(id);
        self.refreshing = refreshing;
        cx.notify();
        Ok(())
    }
    fn toggle(&mut self, cx: &mut Context<Self>) {
        if self.pending.is_some() {
            self.cancel.cancel();
            self.message = "Cancel requested; waiting for receiver cleanup.".into();
            cx.notify();
            return;
        }
        let result = if self.active.is_some() {
            self.send(Command::Stop, cx)
        } else {
            self.capture(cx).and_then(|definition| {
                let config = SnmpReceiverStart {
                    definition: definition.clone(),
                    community: self.fields["community"].read(cx).value().to_string(),
                    allow_network: self.allow_network,
                };
                config.validate()?;
                self.definition = definition;
                self.snapshot = None;
                self.table.update(cx, |table, cx| {
                    table.delegate_mut().rows.clear();
                    table.refresh(cx);
                });
                self.send(Command::Start(config), cx)
            })
        };
        self.message = match result {
            Ok(()) => "Receiver operation pending; no automatic retry.".into(),
            Err(error) => error,
        };
        cx.notify();
    }
    fn complete(&mut self, event: Event, cx: &mut Context<Self>) {
        if self.pending.as_deref() != Some(&event.id) {
            return;
        }
        self.pending = None;
        self.refreshing = false;
        match event.result {
            Ok(Outcome::Running { info, snapshot }) => {
                self.message = if snapshot.running {
                    format!("Listening on {} | {} retained | {} evicted | {} policy rejected. Source IP is not authenticated; ACK sent is local only.",info.bind,snapshot.events.len(),snapshot.evicted,snapshot.policy_rejected)
                } else {
                    format!(
                        "Receiver stopped unexpectedly: {}. Stop to retire its owner.",
                        snapshot
                            .error
                            .as_deref()
                            .unwrap_or("no task outcome available")
                    )
                };
                self.active = Some(info);
                self.table.update(cx, |table, cx| {
                    table.delegate_mut().rows = snapshot.events.clone();
                    table.refresh(cx);
                });
                self.snapshot = Some(snapshot);
            }
            Ok(Outcome::Stopped) => {
                self.active = None;
                self.message =
                    "Stopped and cleanup acknowledged. Retained observations are stale.".into();
                if let Some(snapshot) = &mut self.snapshot {
                    snapshot.running = false;
                }
            }
            Err(error) => {
                self.active = None;
                self.message = format!("{error}. Retained observations are stale; no replay.");
                if let Some(snapshot) = &mut self.snapshot {
                    snapshot.running = false;
                }
            }
        }
        cx.notify();
    }
}
impl Drop for SnmpReceiverView {
    fn drop(&mut self) {
        self.cancel.cancel();
        self.runtime.stop();
    }
}
