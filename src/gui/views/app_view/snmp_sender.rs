use super::*;
use crate::gui::industrial::snmp_sender::{self as runtime, Event, Request};
use rustman_iot_api::snmp::notification::{SnmpNotificationKind, SnmpSendOutcome};
use rustman_iot_application::{snmp_notification::NotificationDraft, snmp_value as values};
use std::collections::BTreeMap;
use tokio_util::sync::CancellationToken;
mod render;
mod table;

pub(super) struct SnmpSenderView {
    draft: NotificationDraft,
    fields: BTreeMap<&'static str, Entity<InputState>>,
    table: Entity<TableState<table::Bindings>>,
    runtime: runtime::Handle,
    pending: Option<String>,
    cancel: CancellationToken,
    message: String,
}
pub(super) struct Save;
impl EventEmitter<Save> for SnmpSenderView {}
impl SnmpSenderView {
    pub(super) fn new(
        draft: Option<NotificationDraft>,
        runtime: runtime::Handle,
        mut events: tokio::sync::mpsc::Receiver<Event>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let draft = draft.unwrap_or_default();
        let fields = [
            ("host", draft.host.clone()),
            ("port", draft.port.to_string()),
            ("timeout", draft.timeout_ms.to_string()),
            ("oid", draft.trap_oid.clone()),
            ("uptime", draft.uptime_ticks.to_string()),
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
                table::Bindings {
                    owner,
                    rows: draft.bindings.clone(),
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
        Self {
            draft,
            fields,
            table,
            runtime,
            pending: None,
            cancel: CancellationToken::new(),
            message: "Idle. Each Send emits one notification; Save never sends.".into(),
        }
    }
    pub(super) fn capture(&self, cx: &App) -> Result<NotificationDraft, String> {
        let mut draft = self.draft.clone();
        draft.host = self.fields["host"].read(cx).value().trim().into();
        draft.port = self.fields["port"]
            .read(cx)
            .value()
            .trim()
            .parse()
            .map_err(|_| "Port must be 1..65535")?;
        draft.timeout_ms = self.fields["timeout"]
            .read(cx)
            .value()
            .trim()
            .parse()
            .map_err(|_| "Timeout must be 100..30000 ms")?;
        draft.trap_oid = self.fields["oid"].read(cx).value().trim().into();
        draft.uptime_ticks = self.fields["uptime"]
            .read(cx)
            .value()
            .trim()
            .parse()
            .map_err(|_| "Uptime must be an unsigned 32-bit tick count")?;
        draft.validate()?;
        Ok(draft)
    }
    pub(super) fn saved_definition(&self, cx: &App) -> Option<NotificationDraft> {
        Some(self.capture(cx).unwrap_or_else(|_| self.draft.clone()))
    }
    pub(super) fn editing(&self, cx: &App) -> bool {
        self.table.read(cx).delegate().editing.is_some()
    }
    fn send(&mut self, cx: &mut Context<Self>) {
        if self.pending.is_some() {
            self.cancel.cancel();
            self.message =
                "Cancel requested. A submitted notification cannot be recalled; no replay.".into();
            cx.notify();
            return;
        }
        let result = self.capture(cx).and_then(|draft| {
            let config = draft.prepare(self.fields["community"].read(cx).value().to_string())?;
            let id = uuid::Uuid::new_v4().to_string();
            self.cancel = CancellationToken::new();
            self.runtime.send(Request {
                id: id.clone(),
                config,
                cancel: self.cancel.clone(),
            })?;
            self.pending = Some(id);
            self.draft = draft;
            Ok(())
        });
        self.message = match result {
            Ok(()) => {
                "Sending once; waiting for outcome and sender cleanup. No automatic retry.".into()
            }
            Err(error) => error,
        };
        cx.notify();
    }
    fn complete(&mut self, event: Event, cx: &mut Context<Self>) {
        if self.pending.as_deref() != Some(&event.id) {
            return;
        }
        self.pending = None;
        self.message=match event.result {
            Ok(SnmpSendOutcome::DatagramSent)=>"Trap submitted locally. Receiver delivery and processing are not confirmed.".into(),
            Ok(SnmpSendOutcome::ReceiverAcknowledged)=>"Inform acknowledged by receiver. This is not proof of durable storage or application processing.".into(),
            Err(error)=>error,
        };
        cx.notify();
    }
    fn apply_draft(&mut self, draft: NotificationDraft, cx: &mut Context<Self>) {
        self.draft = draft;
        self.table.update(cx, |table, cx| {
            table.delegate_mut().rows = self.draft.bindings.clone();
            table.delegate_mut().editing = None;
            table.refresh(cx);
        });
        self.message = "Draft changed. Save persists; only Send emits a notification.".into();
        cx.notify();
    }
    fn add(&mut self, cx: &mut Context<Self>) {
        match self.capture(cx).and_then(|draft| draft.add()) {
            Ok(draft) => self.apply_draft(draft, cx),
            Err(error) => {
                self.message = error;
                cx.notify();
            }
        }
    }
    fn delete(&mut self, row: usize, cx: &mut Context<Self>) {
        if self.pending.is_some() || self.editing(cx) {
            return;
        }
        if row < self.draft.bindings.len() {
            let mut draft = self.draft.clone();
            draft.bindings.remove(row);
            self.apply_draft(draft, cx);
        }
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
        row: usize,
        field: &'static str,
        value: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.pending.is_some() || self.editing(cx) {
            return;
        }
        let choices = if field == "kind" {
            values::VALUE_KINDS.iter().map(|s| (*s).into()).collect()
        } else {
            Vec::new()
        };
        let owner = cx.entity().downgrade();
        let cancel_owner = owner.clone();
        let original = self.draft.bindings.get(row).cloned();
        let editor = cx.new(|cx| {
            point_cell::PointCellEditor::new(
                value,
                choices,
                if field == "kind" {
                    "Change wire type and reset draft value; no send"
                } else {
                    "Apply to draft; no send"
                },
                move |value, window, cx| {
                    owner
                        .update(cx, |this, cx| {
                            if this.pending.is_some()
                                || this.draft.bindings.get(row) != original.as_ref()
                            {
                                return Err("Binding changed; cancel and reopen the cell".into());
                            }
                            let draft = this.capture(cx)?.edit(row, field, value)?;
                            this.apply_draft(draft, cx);
                            this.cancel_cell(window, cx);
                            Ok(())
                        })
                        .unwrap_or_else(|_| Err("Sender workspace closed".into()))
                },
                move |window, cx| {
                    let _ = cancel_owner.update(cx, |this, cx| this.cancel_cell(window, cx));
                },
                window,
                cx,
            )
        });
        self.table.update(cx, |table, cx| {
            table.delegate_mut().editing = Some((row, field, editor));
            table.refresh(cx);
            table.scroll_to_col(
                ["oid", "kind", "value"]
                    .iter()
                    .position(|key| *key == field)
                    .unwrap_or(0),
                cx,
            );
            table.scroll_to_row(row, cx);
        });
        cx.notify();
    }
}
impl Drop for SnmpSenderView {
    fn drop(&mut self) {
        self.cancel.cancel();
        self.runtime.stop();
    }
}
