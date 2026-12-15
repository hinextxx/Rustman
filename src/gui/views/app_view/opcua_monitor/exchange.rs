use super::*;
use crate::gui::industrial::definition_exchange::PointTableFormat;
use rustman_iot_application::monitor_exchange::MonitorDocument;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MonitorExchangeScope {
    pub drafts: Vec<MonitorDraft>,
    pub(super) revision: u64,
    pub(crate) selected: Option<usize>,
    selection: BTreeSet<String>,
    fields: Vec<String>,
}

impl OpcUaMonitorView {
    pub(crate) fn prepare_import(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        self.exchange_scope(cx)?;
        self.capture(cx)
    }

    pub(super) fn exchange_blocked(&self) -> bool {
        self.has_cell_edit() || self.browsing
            || definitions_locked(
                self.busy,
                self.recovering(),
                self.recovery_cancel_requested,
                !self.active.is_empty(),
            )
    }

    pub(crate) fn exchange_scope(&self, cx: &App) -> Result<MonitorExchangeScope, String> {
        self.ensure_cell_finished()?;
        if self.exchange_blocked() {
            return Err(
                "Stop monitoring, recovery and pending operations before exchanging definitions"
                    .into(),
            );
        }
        Ok(self.definition_scope(cx))
    }

    pub(super) fn definition_scope(&self, cx: &App) -> MonitorExchangeScope {
        MonitorExchangeScope {
            drafts: self.drafts.clone(),
            revision: self.scope_revision,
            selected: self.selected,
            selection: self.selected_nodes.clone(),
            fields: [
                &self.name,
                &self.publishing,
                &self.sampling,
                &self.queue,
                &self.deadband,
            ]
            .iter()
            .map(|v| v.read(cx).value().to_string())
            .collect(),
        }
    }

    pub(crate) fn export_document(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Result<MonitorDocument, String> {
        self.exchange_scope(cx)?;
        self.capture(cx)?;
        let doc =
            MonitorDocument::from_draft(self.current().ok_or("No monitoring group selected")?);
        doc.validate()?;
        Ok(doc)
    }

    pub(crate) fn replace_pasted_groups(&mut self, drafts: Vec<MonitorDraft>, window: &mut Window, cx: &mut Context<Self>) {
        self.replace_managed_groups(drafts, window, cx);
        self.message = "Nodes appended inactive. Save explicitly; Subscribe starts monitoring.".into();
        self.table.read(cx).focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    pub(crate) fn replace_imported_groups(
        &mut self,
        drafts: Vec<MonitorDraft>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.block_cell_action(cx) {
            return;
        }
        self.scope_revision = self.scope_revision.wrapping_add(1);
        self.drafts = drafts;
        self.samples.clear();
        self.fresh.clear();
        self.group_errors.clear();
        self.trend.clear();
        self.load_group(self.drafts.len() - 1, window, cx);
        self.message =
            "Group imported inactive. Save explicitly; Subscribe starts monitoring.".into();
        self.refresh(cx);
    }

    pub(super) fn exchange_toolbar(&self, cx: &Context<Self>) -> impl IntoElement {
        let blocked = self.exchange_blocked();
        h_flex().gap_1().flex_wrap()
            .child(Button::new("monitor-batch-write").small().label(tr("Batch write / report"))
                .tooltip("Select 1..16 nodes and stop monitoring; explicit scalar types and confirmation required")
                .on_click(cx.listener(|_, _, _, cx| cx.emit(MonitorEvent::BatchWrite))))
            .child(Button::new("monitor-values-export").small().label(tr("Values"))
                .tooltip("Capture the group's acquired values without reading or subscribing")
                .disabled(self.has_cell_edit() || self.browsing || self.current().is_none_or(|d| d.config.nodes.is_empty()))
                .on_click(cx.listener(|this, _, _, cx| {
                    if !this.block_cell_action(cx) { cx.emit(MonitorEvent::ExportValues); }
                })))
            .child(Button::new("monitor-paste").small().label(tr("Paste nodes"))
                .tooltip(tr("Append inactive node definitions from CSV or TSV"))
                .disabled(blocked || self.selected.is_none())
                .on_click(cx.listener(|this, _, _, cx| { if !this.exchange_blocked() { cx.emit(MonitorEvent::Paste); } })))
            .child(Button::new("monitor-import").small().icon(IconName::FolderOpen).label(tr("Import"))
                .tooltip(tr("Import an inactive monitoring group, not service definitions"))
                .disabled(blocked || self.drafts.len()>=rustman_iot_api::MAX_MONITOR_GROUPS)
                .on_click(cx.listener(|this,_,_,cx| {
                    if !this.exchange_blocked() { cx.emit(MonitorEvent::Import); }
                })))
            .children([PointTableFormat::Csv,PointTableFormat::Json].into_iter().map(|format|
                Button::new(gpui_kit::ElementId::Name(format!("monitor-export-{}",format.extension()).into())).small().label(format.label())
                    .tooltip("Export the selected group's definitions, without values or connection state")
                    .disabled(blocked || self.current().is_none_or(|d| d.config.nodes.is_empty()))
                    .on_click(cx.listener(move |this,_,_,cx| {
                        if !this.exchange_blocked() { cx.emit(MonitorEvent::Export(format)); }
                    }))))
            .child(Button::new("monitor-exchange-save").small().label(tr("Save")).disabled(blocked)
                .on_click(cx.listener(|this,_,_,cx| {
                    if this.block_cell_action(cx) || this.exchange_blocked() { return; }
                    match this.capture(cx) {
                        Ok(())=> { cx.emit(MonitorEvent::Save); this.message="Monitoring definitions queued for workspace save".into(); cx.notify(); },
                        Err(e)=>this.failure(&e,cx),
                    }
                })))
    }
}

fn definitions_locked(pending: bool, recovering: bool, canceling: bool, active: bool) -> bool {
    pending || recovering || canceling || active
}
