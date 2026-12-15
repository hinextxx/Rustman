use super::*;
use crate::gui::industrial::snmp::{self, Command, Request};
use rustman_iot_api::snmp::SnmpCompletion;
use rustman_iot_application::snmp::{SnmpActivity, SnmpReadMode, SnmpWorkspaceDraft};
use std::collections::BTreeMap;
use tokio_util::sync::CancellationToken;
mod render;
mod table;

pub(super) struct SnmpWorkspaceView {
    draft: SnmpWorkspaceDraft,
    fields: BTreeMap<&'static str, Entity<InputState>>,
    runtime: snmp::Handle,
    activity: SnmpActivity,
    cancel: CancellationToken,
    next_poll: std::time::Instant,
    table: Entity<TableState<table::Observations>>,
    message: String,
}
pub(super) struct Save;
impl EventEmitter<Save> for SnmpWorkspaceView {}

impl SnmpWorkspaceView {
    pub(super) fn new(
        draft: SnmpWorkspaceDraft,
        runtime: snmp::Handle,
        mut events: tokio::sync::mpsc::Receiver<snmp::Event>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let fields = [
            ("host", draft.host.clone()),
            ("port", draft.port.to_string()),
            ("timeout", draft.timeout_ms.to_string()),
            ("community", String::new()),
            ("oids", draft.oids.clone()),
            ("repetitions", draft.repetitions.to_string()),
            ("rows", draft.rows.to_string()),
            ("pages", draft.pages.to_string()),
            ("poll", draft.poll_interval_ms.to_string()),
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
                        this.read(cx);
                    }
                })
                .is_err()
            {
                break;
            }
        })
        .detach();
        Self { draft, fields, runtime, activity: SnmpActivity::default(), cancel: CancellationToken::new(),
            next_poll: std::time::Instant::now(), table: cx.new(|cx| TableState::new(table::Observations { rows: Vec::new() }, window, cx)),
            message: "Disconnected. Enter a community to prepare an endpoint; Read verifies reachability.".into() }
    }

    fn capture(&self, cx: &App) -> Result<SnmpWorkspaceDraft, String> {
        let text = |key| self.fields[key].read(cx).value().trim().to_string();
        let draft = SnmpWorkspaceDraft {
            host: text("host"),
            port: text("port").parse().map_err(|_| "Port must be 1..65535")?,
            timeout_ms: text("timeout")
                .parse()
                .map_err(|_| "Timeout must be numeric")?,
            mode: self.draft.mode,
            oids: text("oids"),
            repetitions: text("repetitions")
                .parse()
                .map_err(|_| "Repetitions must be numeric")?,
            rows: text("rows")
                .parse()
                .map_err(|_| "Row limit must be numeric")?,
            pages: text("pages")
                .parse()
                .map_err(|_| "Page limit must be numeric")?,
            poll_interval_ms: text("poll")
                .parse()
                .map_err(|_| "Poll interval must be numeric")?,
        };
        draft.validate()?;
        Ok(draft)
    }
    pub(super) fn saved_draft(&self, cx: &App) -> SnmpWorkspaceDraft {
        self.capture(cx).unwrap_or_else(|_| self.draft.clone())
    }
    fn send(&mut self, command: Command, cx: &mut Context<Self>) {
        let id = uuid::Uuid::new_v4().to_string();
        if !self.activity.begin(id.clone()) {
            return;
        }
        if let Err(error) = self.runtime.send(Request {
            id: id.clone(),
            command,
            cancel: self.cancel.clone(),
        }) {
            self.activity.finish(&id, false);
            self.cancel.cancel();
            self.message = error;
        } else {
            self.message = "Operation pending; previous observations are not current.".into();
        }
        cx.notify();
    }
    fn connect(&mut self, cx: &mut Context<Self>) {
        let result = self.capture(cx).and_then(|draft| {
            let config = draft.connection(self.fields["community"].read(cx).value().to_string())?;
            self.draft = draft;
            Ok(config)
        });
        match result {
            Ok(config) => {
                self.cancel.cancel();
                self.cancel = CancellationToken::new();
                self.clear_rows(cx);
                self.send(Command::Connect(config), cx);
            }
            Err(error) => {
                self.message = error;
                cx.notify();
            }
        }
    }
    fn read(&mut self, cx: &mut Context<Self>) {
        if !self.activity.connected || self.activity.pending() {
            return;
        }
        match self.capture(cx).and_then(|draft| {
            let command = draft.command()?;
            self.draft = draft;
            Ok(command)
        }) {
            Ok(command) => self.send(Command::Read(command), cx),
            Err(error) => {
                self.activity.polling = false;
                self.message = error;
                cx.notify();
            }
        }
    }
    pub(super) fn pause_polling(&mut self, cx: &mut Context<Self>) {
        if self.activity.polling {
            self.message = if self.activity.pending() {
                "Polling stopped; the pending read may finish. Cancel retires the connection.".into()
            } else {
                format!("{} Polling stopped.", self.message.trim_end_matches(" Polling after completion."))
            };
        }
        self.activity.polling = false;
        cx.notify();
    }
    fn stop(&mut self, cx: &mut Context<Self>) {
        self.cancel.cancel();
        self.activity.stop();
        self.message =
            "Disconnected; retained observations are stale. No operation will be replayed.".into();
        cx.notify();
    }
    fn complete(&mut self, event: snmp::Event, cx: &mut Context<Self>) {
        if !self.activity.finish(&event.id, event.result.is_ok()) {
            return;
        }
        match event.result {
            Ok(Some(reply)) => {
                if reply.completion != SnmpCompletion::Complete {
                    self.activity.polling = false;
                }
                self.message = format!(
                    "{} rows / {} pages | {:?}: {} | Local observation time; non-atomic.{}",
                    reply.bindings.len(),
                    reply.pages,
                    reply.completion,
                    reply.message,
                    if self.activity.polling {
                        " Polling after completion."
                    } else {
                        ""
                    }
                );
                self.table.update(cx, |table, cx| {
                    table.delegate_mut().rows = reply.bindings;
                    table.refresh(cx);
                });
                self.next_poll =
                    std::time::Instant::now() + Duration::from_millis(self.draft.poll_interval_ms);
            }
            Ok(None) => {
                self.message =
                    "UDP endpoint prepared; reachability is not verified until Read. No v3 or SET."
                        .into()
            }
            Err(error) => {
                self.cancel.cancel();
                self.activity.stop();
                self.message =
                    format!("{error}. Reconnect required; retained observations are stale.");
            }
        }
        cx.notify();
    }
    fn clear_rows(&mut self, cx: &mut Context<Self>) {
        self.table.update(cx, |table, cx| {
            table.delegate_mut().rows.clear();
            table.refresh(cx);
        });
    }
}
impl Drop for SnmpWorkspaceView {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}
