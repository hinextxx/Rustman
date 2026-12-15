use super::*;
use gpui_kit::component::{
    dialog::DialogButtonProps, input::Input, select::Select, text::TextView, Disableable, WindowExt,
};
use rustman_iot_api::ProtocolId;
use rustman_iot_application::batch_write::{
    Target, WritePlan, WriteReport, WriteSequence, MAX_BATCH_WRITES, OPCUA_SCALAR_TYPES,
};
use std::sync::Arc;

#[derive(Clone, PartialEq)]
enum Scope {
    Points(point_lists::PointExchangeScope),
    Monitor(opcua_monitor::MonitorExchangeScope),
}

pub(super) struct BatchSession {
    id: String,
    revision: u64,
    monitor: bool,
    cancel: tokio_util::sync::CancellationToken,
    view: Entity<Progress>,
}
impl Drop for BatchSession {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

struct Progress {
    id: String,
    protocol: ProtocolId,
    started_at: String,
    report: WriteReport,
    cancel: tokio_util::sync::CancellationToken,
}
impl Render for Progress {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let text = self
            .report
            .labels
            .iter()
            .zip(&self.report.outcomes)
            .enumerate()
            .map(|(i, (label, outcome))| {
                use rustman_iot_application::batch_write::Outcome;
                let status = match outcome {
                    Outcome::NotSent => "Not sent".into(),
                    Outcome::InFlight => "In flight; acknowledgment pending".into(),
                    Outcome::Acknowledged => "Acknowledged; not read back".into(),
                    Outcome::Uncertain(error) => format!("Uncertain: {error}"),
                };
                format!("{}. {label}\n   {status}", i + 1)
            })
            .collect::<Vec<_>>()
            .join("\n\n");
        v_flex().size_full().min_h_0().gap_2()
            .child(format!("{} | {}", self.protocol, self.started_at))
            .child(self.report.reason.clone())
            .when(self.cancel.is_cancelled() && !self.report.finished, |v| v.child("Stop requested; waiting for the in-flight reply. No remaining writes will be sent."))
            .child("Acknowledgment is not read-back or physical actuation verification. Cancellation cannot undo an in-flight write.")
            .child(Button::new("batch-stop").label(tr("Stop remaining writes"))
                .disabled(self.report.finished || self.cancel.is_cancelled())
                .on_click(cx.listener(|this, _, _, cx| { this.cancel.cancel(); cx.notify(); })))
            .child(div().flex_1().min_h_0().overflow_hidden().child(TextView::markdown("batch-report-text", markdown_code_block("text", &text)).scrollable(true).selectable(true)))
    }
}

impl RustmanAppView {
    fn batch_scope(&self, monitor: bool, cx: &App) -> Result<Scope, String> {
        if self.workspaces.frozen || self.shutdown_pending {
            return Err("Workspace is closing; no new device writes are allowed".into());
        }
        if monitor {
            self.industrial
                .monitor
                .read(cx)
                .exchange_scope(cx)
                .map(Scope::Monitor)
        } else {
            self.industrial
                .points
                .read(cx)
                .exchange_scope(cx)
                .map(Scope::Points)
        }
    }

    pub(super) fn open_batch_write(&mut self, monitor: bool, cx: &mut Context<Self>) {
        if self.industrial.batch_write.is_some() {
            self.show_batch_report(cx);
            return;
        }
        let prepared: Result<_, String> = (|| {
            if self.industrial.operation_pending {
                return Err("Wait for the current operation".into());
            }
            let protocol = self
                .industrial
                .connected_protocol
                .clone()
                .ok_or("Connect first")?;
            if (monitor && protocol != ProtocolId::OpcUa)
                || (!monitor && !rustman_iot_application::batch_write::supports_point_batch(&protocol))
            {
                return Err("Connect to the selected supported batch-write protocol".into());
            }
            let scope = self.batch_scope(monitor, cx)?;
            if matches!(&scope, Scope::Points(scope) if scope.protocol != protocol) {
                return Err("Connect to the selected point list's transport before writing".into());
            }
            let targets = if monitor {
                self.industrial.monitor.read(cx).batch_targets(cx)?
            } else {
                self.industrial.points.read(cx).batch_targets(cx)?
            };
            if targets.is_empty() || targets.len() > MAX_BATCH_WRITES {
                return Err("Select 1..16 points first, then stop acquisition/monitoring".into());
            }
            Ok((protocol, scope, targets))
        })();
        let (protocol, scope, targets) = match prepared {
            Ok(value) => value,
            Err(error) => {
                self.set_local_error_message(error, cx);
                return;
            }
        };
        let workspace = self.workspaces.identity();
        let revision = self.industrial.runtime.client_revision();
        let parent = cx.entity();
        self.defer_dialog_open(None, cx, move |window, cx| {
            let fields = Arc::new(targets.iter().map(|target| {
                let value = cx.new(|cx| InputState::new(window, cx).localized_placeholder("Explicit new value", window, cx).validate(|s, _| s.len() <= 1024));
                let kind = matches!(target, Target::OpcUa { .. }).then(|| cx.new(|cx| SelectState::new(OPCUA_SCALAR_TYPES.to_vec(), None, window, cx)));
                (value, kind)
            }).collect::<Vec<_>>());
            let validation = cx.new(|_| String::new());
            let initial_focus = fields[0].0.read(cx).focus_handle(cx);
            window.open_alert_dialog(cx, move |dialog, window, cx| {
                let layout = ui_layout::DialogLayout::new(window.viewport_size(), px(820.));
                let mut form = layout.scrolling_form(px(360.)).gap_2();
                for (i, (target, (value, kind))) in targets.iter().zip(fields.iter()).enumerate() {
                    let label = match target {
                        Target::Modbus(p) => format!("{}. {} | {} | unit {} | {}", i + 1, p.name, p.target, p.unit, p.data_type),
                        Target::PlcWord(p) => format!("{}. {} | {} | {} (experimental D-word batch)", i + 1, p.name, p.target, p.data_type),
                        Target::OpcUa { node, .. } => format!("{}. {node}", i + 1),
                    };
                    form = form.child(v_flex().w_full().gap_1().child(label).child(h_flex().w_full().min_w_0().gap_2()
                        .when_some(kind.as_ref(), |row, kind| row.child(ui_layout::fixed_form_control(px(140.)).child(Select::new(kind).w_full())))
                        .child(div().flex_1().min_w_0().child(Input::new(value).w_full()))));
                }
                let parent = parent.clone(); let fields = fields.clone(); let targets = targets.clone();
                let protocol = protocol.clone(); let scope = scope.clone(); let workspace = workspace.clone();
                let validation = validation.clone();
                layout.frame(dialog).title(tr("Prepare sequential writes"))
                    .child("All selected rows, including hidden selections. Scalars only; no scaling inversion. FINS/MC: experimental canonical D0..D65535 uint16/int16 only, base 0/big order/no byte swap. OPC UA type and write access must match the server. Nothing is sent until a second confirmation.")
                    .when(!validation.read(cx).is_empty(), |d| d.child(div().text_color(cx.theme().danger).child(validation.read(cx).clone())))
                    .child(form).confirm().button_props(DialogButtonProps::default().show_cancel(true).ok_text(tr("Preview")))
                    .on_ok(move |_, _, cx| parent.update(cx, |this, cx| {
                        if this.workspaces.identity() != workspace || this.industrial.runtime.client_revision() != revision
                            || this.industrial.operation_pending || this.batch_scope(monitor, cx).as_ref() != Ok(&scope) {
                            this.set_local_error_message("Session, selection or definitions changed; reopen batch writing", cx); return false;
                        }
                        let values = targets.iter().zip(fields.iter()).map(|(target, (value, kind))| {
                            let target = match target {
                                Target::OpcUa { node, .. } => Target::OpcUa { node: node.clone(), data_type: kind.as_ref().and_then(|v| v.read(cx).selected_value().copied()).unwrap_or("").into() },
                                other => other.clone(),
                            };
                            (target, value.read(cx).value().to_string())
                        }).collect();
                        match WritePlan::prepare(protocol.clone(), values) {
                            Ok(plan) => { this.confirm_batch_write(plan, monitor, scope.clone(), revision, cx); true }
                            Err(error) => {
                                validation.update(cx, |v, cx| { *v = error.clone(); cx.notify(); });
                                this.set_local_error_message(error, cx); false
                            }
                        }
                    }))
            });
            initial_focus.focus(window, cx);
        });
    }

    fn confirm_batch_write(
        &mut self,
        plan: WritePlan,
        monitor: bool,
        scope: Scope,
        revision: u64,
        cx: &mut Context<Self>,
    ) {
        let owner = cx.entity();
        let workspace = self.workspaces.identity();
        self.open_deferred_confirmation(cx, move |dialog, window, _| {
            let layout = ui_layout::DialogLayout::new(window.viewport_size(), px(800.));
            let text = plan.items().iter().enumerate().map(|(i, v)| format!("{}. {}", i + 1, v.label)).collect::<Vec<_>>().join("\n");
            let owner = owner.clone(); let workspace = workspace.clone(); let scope = scope.clone(); let plan = plan.clone();
            layout.frame(dialog).title(tr("Confirm device writes"))
                .child("Sequential, NOT atomic. Stop on first failure. No rollback, retry, read-back or reconnect replay. Earlier writes remain applied; failed writes may have reached the device.")
                .child(layout.pane(px(260.)).child(TextView::markdown("write-batch-preview", markdown_code_block("text", &text)).scrollable(true).selectable(true)))
                .confirm().button_props(DialogButtonProps::default().show_cancel(true).ok_text(tr("Write selected points")))
                .on_ok(move |_, _, cx| owner.update(cx, |this, cx| {
                    if this.workspaces.identity() != workspace || this.industrial.runtime.client_revision() != revision
                        || this.industrial.operation_pending || this.batch_scope(monitor, cx).as_ref() != Ok(&scope) {
                        this.set_local_error_message("Write preview is stale; reopen and review again", cx); return false;
                    }
                    let id = uuid::Uuid::new_v4().to_string(); let cancel = tokio_util::sync::CancellationToken::new();
                    let view = cx.new(|_| Progress { id: id.clone(), protocol: plan.protocol().clone(), started_at: chrono::Utc::now().to_rfc3339(), report: WriteSequence::new(plan.clone()).report(), cancel: cancel.clone() });
                    if let Err(error) = this.industrial.runtime.send(IndustrialCommand::WriteBatch { plan: plan.clone(), run_id: id.clone(), cancel: cancel.clone() }) {
                        this.set_local_error_message(format!("No writes queued: {error}"), cx); return false;
                    }
                    if monitor { this.industrial.monitor.update(cx, |v, cx| v.begin_batch(cx)); }
                    else { this.industrial.points.update(cx, |v, cx| v.begin_batch(id.clone(), cancel.clone(), cx)); }
                    this.industrial.batch_write = Some(BatchSession { id, revision, monitor, cancel, view });
                    this.industrial.operation_pending = true;
                    this.show_batch_report(cx);
                    true
                }))
        });
    }

    pub(super) fn apply_batch_report(
        &mut self,
        id: &str,
        report: WriteReport,
        cx: &mut Context<Self>,
    ) {
        let Some(batch) = &self.industrial.batch_write else {
            return;
        };
        if batch.id != id || batch.revision != self.industrial.runtime.client_revision() {
            return;
        }
        let finished = report.finished;
        let uncertain = report.outcomes.iter().any(|v| matches!(v, rustman_iot_application::batch_write::Outcome::Uncertain(_)));
        let reason = report.reason.clone();
        batch.view.update(cx, |v, cx| {
            v.report = report;
            cx.notify();
        });
        if finished {
            if batch.monitor {
                self.industrial
                    .monitor
                    .update(cx, |v, cx| v.failure(&reason, cx));
            } else {
                self.industrial
                    .points
                    .update(cx, |v, cx| v.write_result(id, &reason, cx));
            }
            self.industrial.operation_pending = false;
            if uncertain { self.set_local_error_message(reason, cx); }
            else { self.set_local_toast_message(reason, cx); }
        }
    }

    fn show_batch_report(&mut self, cx: &mut Context<Self>) {
        let Some(batch) = &self.industrial.batch_write else {
            return;
        };
        if batch.revision != self.industrial.runtime.client_revision()
            && !batch.view.read(cx).report.finished
        {
            batch.cancel.cancel();
            batch.view.update(cx, |v, cx| {
                for outcome in &mut v.report.outcomes {
                    if matches!(outcome, rustman_iot_application::batch_write::Outcome::InFlight | rustman_iot_application::batch_write::Outcome::NotSent) {
                        *outcome = rustman_iot_application::batch_write::Outcome::Uncertain("Session changed before the final report; inspect the device, never replay automatically".into());
                    }
                }
                v.report.finished = true;
                v.report.reason = "Original session retired; remaining writes canceled".into();
                cx.notify();
            });
        }
        let view = batch.view.clone();
        let id = batch.id.clone();
        let owner = cx.entity();
        self.open_deferred_dialog(cx, move |dialog, window, cx| {
            let layout = ui_layout::DialogLayout::new(window.viewport_size(), px(860.));
            let parent = owner.clone();
            let id = id.clone();
            let export = view.clone();
            let export_owner = owner.clone();
            layout
                .frame(dialog)
                .title(tr("Sequential write report"))
                .child(layout.pane(px(380.)).child(view.clone()))
                .child(
                    h_flex()
                        .gap_2()
                        .child(Button::new("batch-export").label(tr("Export report")).on_click(
                            move |_, _, cx| {
                                let state = export.read(cx);
                                let bytes = serde_json::to_vec_pretty(&serde_json::json!({
                                    "schema": "rustman.write-report.v1", "run_id": state.id,
                                    "protocol": state.protocol, "started_at": state.started_at,
                                    "semantics": "Sequential acknowledgments only; no automatic retries, readback or rollback",
                                    "report": state.report,
                                }));
                                export_owner.update(cx, |this, cx| match bytes {
                                    Ok(bytes) => this.prompt_write_bytes_file(
                                        bytes,
                                        "write-report.json".into(),
                                        "save",
                                        "Write report",
                                        cx,
                                    ),
                                    Err(error) => {
                                        this.set_local_error_message(error.to_string(), cx)
                                    }
                                });
                            },
                        ))
                        .child(
                            Button::new("batch-dismiss")
                                .label(tr("Dismiss finished report"))
                                .disabled(!view.read(cx).report.finished)
                                .on_click(move |_, window, cx| {
                                    parent.update(cx, |this, cx| {
                                        if this.industrial.batch_write.as_ref().is_some_and(|b| {
                                            b.id == id && b.view.read(cx).report.finished
                                        }) {
                                            this.industrial.batch_write = None;
                                        }
                                    });
                                    window.close_dialog(cx);
                                }),
                        ),
                )
        });
    }
}
