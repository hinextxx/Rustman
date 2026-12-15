use super::*;
use gpui_kit::component::{Disableable, WindowExt, text::TextView};
use rustman_application::{
    simulator::{ServiceRuntimeSnapshot, SimulatorId},
    simulators::LocalSimulators,
};

struct RuntimeInspector {
    owner: WeakEntity<RustmanAppView>,
    kind: SimulatorKind,
    id: SimulatorId,
    controller: LocalSimulators,
    snapshot: Option<ServiceRuntimeSnapshot>,
    pending: bool,
    status: String,
    revision: usize,
}
impl RuntimeInspector {
    fn clear_observations(&mut self, cx: &mut Context<Self>) {
        if self.pending || !self.valid(cx) { return; }
        self.pending = true;
        let controller = self.controller.clone();
        let id = self.id.clone();
        let job = tokio::spawn(async move { controller.clear_observations(id).await });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                this.pending = false;
                this.snapshot = None;
                this.status = if !this.valid(cx) { "Instance changed; the old action is never retried against its replacement.".into() }
                    else { match result {
                        Ok(Ok(())) => "Observation counters cleared. Runtime values, traffic history and saved configuration are unchanged. Refresh to inspect the new window.".into(),
                        Ok(Err(error)) => error.user_message(),
                        Err(_) => "Counter reset interrupted; outcome unknown. Refresh before any explicit retry.".into(),
                    } };
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
    fn valid(&self, cx: &App) -> bool {
        super::ownership::current_instance(&self.owner, self.kind, &self.id, cx)
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.pending || !self.valid(cx) {
            return;
        }
        self.pending = true;
        cx.notify();
        let controller = self.controller.clone();
        let id = self.id.clone();
        let job = tokio::spawn(async move { controller.runtime_snapshot(id).await });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                this.pending = false;
                this.revision = this.revision.wrapping_add(1);
                if !this.valid(cx) {
                    this.snapshot = None;
                    this.status = "Service retired; old result discarded.".into();
                } else {
                    match result {
                        Ok(Ok(snapshot)) => {
                            this.snapshot = Some(snapshot);
                            this.status = "Explicit runtime snapshot, not live polling.".into();
                        }
                        Ok(Err(e)) => {
                            this.snapshot = None;
                            this.status = e.user_message();
                        }
                        Err(_) => {
                            this.snapshot = None;
                            this.status = "Runtime snapshot task interrupted.".into();
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
}
impl Render for RuntimeInspector {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let valid = self.valid(cx);
        let details = self.snapshot.as_ref().filter(|_| valid).map(|s| {
            let peers = s.manual_receivers.map_or_else(|| "Unavailable for this service".into(), |v| format!("{v} (manual WS/SSE streams or configured Socket.IO namespace only; not total connected peers)"));
            let task = match s.listener_task_finished { Some(true) => "Listener task ended; Stop this instance before restarting", Some(false) => "Listener task is running", None => "Worker liveness not sampled by this snapshot" };
            format!("Instance: {}\nProtocol: {}\nConfigured bind: {}\nBound endpoint: {}\nUptime: {} ms\n{task}\n\nObservation window: {}\nInbound: {}\nOutbound: {}\nSystem: {}\nRuntime resets since start: {}\nRuntime values resettable: {}\nManual receivers: {peers}\n\nAdvertised endpoints\n{}", s.id, s.kind.label(), s.configured_bind, s.listening, s.uptime_ms, s.observation_window, s.inbound_observations, s.outbound_observations, s.system_observations, s.resets, s.runtime_reset_supported, s.endpoints.iter().map(|e| format!("{}: {}", e.name, e.uri)).collect::<Vec<_>>().join("\n"))
        }).unwrap_or_else(|| "No current snapshot".into());
        v_flex().size_full().min_h_0().gap_2()
            .child("Observations are telemetry events, not requests, bytes, deliveries or latency measurements. Clearing them starts a new observation window and records one system event; concurrent traffic may already add counts. Runtime resets preserve observation totals. Neither action edits saved configuration or stops the listener.")
            .child(h_flex().gap_2().flex_wrap()
                .child(Button::new("service-runtime-refresh").label(tr("Refresh")).disabled(self.pending || !valid).loading(self.pending)
                    .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))))
                .child(Button::new("service-runtime-clear-observations").label(tr("Clear observations")).disabled(self.pending || !valid)
                    .on_click(cx.listener(|this, _, _, cx| this.clear_observations(cx)))))
            .child(if valid { self.status.clone() } else { "Instance stopped, replaced or workspace changed; reopen from the current service.".into() })
            .child(div().flex_1().min_h_0().child(TextView::markdown(("service-runtime", self.revision), markdown_code_block("text", &details)).selectable(true).scrollable(true)))
    }
}
impl RustmanAppView {
    pub(super) fn open_service_runtime(
        &mut self,
        kind: SimulatorKind,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(instance) = self.local_services.instances.get(&kind) else {
            return;
        };
        let owner = cx.entity();
        let view = cx.new(|cx| {
            cx.observe(&owner, |_, _, cx| cx.notify()).detach();
            RuntimeInspector {
                owner: owner.downgrade(),
                kind,
                id: instance.id.clone(),
                controller: self.local_services.controller.clone(),
                snapshot: None,
                pending: false,
                status: "Loading...".into(),
                revision: 0,
            }
        });
        // Refresh checks the parent instance, after its action borrow is released.
        self.defer_dialog_open(None, cx, move |window, cx| {
            view.update(cx, |this, cx| this.refresh(cx));
            window.open_dialog(cx, move |dialog, window, _| {
                let layout = ui_layout::DialogLayout::new(window.viewport_size(), px(780.));
                layout
                    .frame(dialog)
                    .title(tr("Service runtime"))
                    .child(layout.pane(px(420.)).child(view.clone()))
            });
        });
    }
}
