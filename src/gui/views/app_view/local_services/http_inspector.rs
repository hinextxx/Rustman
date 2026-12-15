//! A bounded, explicit snapshot viewer scoped to a live service instance.
use super::*;
use gpui_kit::component::{
    checkbox::Checkbox, select::Select, text::TextView, Disableable, WindowExt,
};
use rustman_application::{
    simulator::{HttpInspectionAction, HttpInspectionSnapshot, SimulatorId},
    simulators::LocalSimulators,
};

struct HttpInspector {
    owner: WeakEntity<RustmanAppView>,
    id: SimulatorId,
    controller: LocalSimulators,
    snapshot: HttpInspectionSnapshot,
    pending: bool,
    dirty_choices: bool,
    choices: Entity<SelectState<SearchableVec<String>>>,
    status: String,
    revision: usize,
}
impl HttpInspector {
    fn valid(&self, cx: &App) -> bool {
        super::ownership::current_instance(&self.owner, SimulatorKind::Http, &self.id, cx)
    }

    fn load(&mut self, action: HttpInspectionAction, cx: &mut Context<Self>) {
        if self.pending {
            return;
        }
        if !self.valid(cx) {
            self.snapshot = Default::default();
            self.dirty_choices = true;
            self.status = "Service instance retired; reopen from the current service.".into();
            cx.notify();
            return;
        }
        let controller = self.controller.clone();
        let id = self.id.clone();
        self.pending = true;
        cx.notify();
        let job = tokio::spawn(async move { controller.inspect_http(id, action).await });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                this.pending = false; this.revision = this.revision.wrapping_add(1); this.dirty_choices = true;
                if !this.valid(cx) { this.snapshot = Default::default(); this.status = "Service instance retired; old inspection discarded.".into(); }
                else { match result {
                    Ok(Ok(snapshot)) => { this.snapshot = snapshot; this.status = "Explicit snapshot; Refresh fetches new observations. No request is sent.".into(); },
                    error => { this.snapshot = Default::default(); this.status = format!("Inspector unavailable: {error:?}"); }
                } }
                cx.notify();
            });
        }).detach();
    }
}
impl Render for HttpInspector {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let valid = self.valid(cx);
        if !valid && !self.snapshot.observations.is_empty() {
            self.snapshot = Default::default();
            self.dirty_choices = true;
            self.revision = self.revision.wrapping_add(1);
        }
        if std::mem::take(&mut self.dirty_choices) {
            let choices: Vec<String> = self
                .snapshot
                .observations
                .iter()
                .rev()
                .map(|r| format!("{} | {} {}", r.sequence, r.method, r.path))
                .collect();
            self.choices.update(cx, |select, cx| {
                select.set_items(SearchableVec::new(choices), window, cx);
                select.set_selected_index(
                    (!self.snapshot.observations.is_empty()).then(IndexPath::default),
                    window,
                    cx,
                );
            });
        }
        let selected = self
            .choices
            .read(cx)
            .selected_value()
            .and_then(|label| label.split(" | ").next())
            .and_then(|s| s.parse::<u64>().ok());
        let row = self
            .snapshot
            .observations
            .iter()
            .find(|r| Some(r.sequence) == selected);
        let text: SharedString = markdown_code_block("json", &row.map(|r| serde_json::to_string_pretty(r).unwrap_or_default()).unwrap_or_else(|| "No retained requests. Send from an external peer or configure a client independently.".into())).into();
        let disabled = self.pending || !valid;
        v_flex().size_full().min_h_0().gap_2()
            .child(format!("Instance: {} | retained: {} / 64 | evicted: {} | skipped under load: {}", self.id, self.snapshot.observations.len(), self.snapshot.evicted, self.snapshot.skipped))
            .child("Session-only, 512 KiB retained; headers masked except Content-Type/Length/Accept, query omitted. Paths and explicitly captured bodies may contain secrets. No response-body capture. Prepared status is not delivery confirmation.")
            .child(h_flex().gap_2().flex_wrap()
                .child(Button::new("http-inspector-refresh").label(tr("Refresh")).disabled(disabled).on_click(cx.listener(|this,_,_,cx|this.load(HttpInspectionAction::Snapshot,cx))))
                .child(Button::new("http-inspector-clear").label(tr("Clear observations")).disabled(disabled).on_click(cx.listener(|this,_,_,cx|this.load(HttpInspectionAction::Clear,cx))))
                .child(Checkbox::new("http-inspector-capture").label(tr("Capture body prefix (may contain secrets)")).checked(self.snapshot.body_capture).disabled(disabled).on_click(cx.listener(|this,enabled,_,cx|this.load(HttpInspectionAction::SetBodyCapture(*enabled),cx)))))
            .child("Capture changes clear observations and affect future requests only. Prefix: up to 8192 bytes, possibly partial if the handler did not consume the whole request. Closing this viewer does not disable capture; turn it off or Stop the service. Clear never resets route sequences.")
            .child(if valid { self.status.clone() } else { "Service stopped or workspace changed; reopen from the current service.".into() })
            .child(div().w_full().h(ui_layout::FORM_CONTROL_HEIGHT).flex_shrink_0().child(Select::new(&self.choices).w_full().disabled(disabled)))
            .child(div().flex_1().min_h_0().overflow_hidden().child(TextView::markdown(("http-inspection-record", self.revision.wrapping_mul(65).wrapping_add(selected.unwrap_or(0) as usize)), text).selectable(true).scrollable(true)))
    }
}
impl RustmanAppView {
    pub(super) fn open_http_service_inspector(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(instance) = self.local_services.instances.get(&SimulatorKind::Http) else {
            return;
        };
        let id = instance.id.clone();
        let controller = self.local_services.controller.clone();
        let owner = cx.entity().downgrade();
        let view = cx.new(|cx| {
            if let Some(owner) = owner.upgrade() { cx.observe(&owner, |_, _, cx| cx.notify()).detach(); }
            let choices = cx.new(|cx| {
                SelectState::new(SearchableVec::<String>::new(Vec::new()), None, window, cx)
            });
            cx.observe(&choices, |_, _, cx| cx.notify()).detach();
            HttpInspector {
                owner,
                id,
                controller,
                snapshot: Default::default(),
                pending: false,
                dirty_choices: false,
                choices,
                status: "Loading...".into(),
                revision: 0,
            }
        });
        let handle = window.window_handle();
        cx.defer(move |cx| {
            let _ = cx.update_window(handle, move |_, window, cx| {
                view.update(cx, |view, cx| view.load(HttpInspectionAction::Snapshot, cx));
                window.open_dialog(cx, move |dialog, window, _| {
                    let layout = ui_layout::DialogLayout::new(window.viewport_size(), px(900.));
                    layout
                        .frame(dialog)
                        .title(tr("HTTP service request inspector"))
                        .child(layout.pane(px(580.)).child(view.clone()))
                });
            });
        });
    }
}
