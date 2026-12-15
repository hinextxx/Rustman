use super::*;
use crate::gui::industrial::definition_exchange::PointTableFormat;
use rustman_iot_application::point_exchange::ClientPointDocument;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PointExchangeScope {
    pub protocol: ProtocolId,
    pub drafts: Vec<PointList>,
    revision: u64,
    selected_points: BTreeSet<String>,
    pub(crate) selected: Option<usize>,
    name: String,
    interval: String,
}

impl PointListsView {
    pub(super) fn import_button(&self, cx: &Context<Self>) -> Button {
        let blocked = self.table.read(cx).delegate().editing.is_some() || self.running
            || self.writing || self.preview.is_some() || self.editor;
        Button::new("client-points-import").small().icon(IconName::FolderOpen).label(tr("Import"))
            .tooltip("Import a new inactive client list from CSV or JSON; apply edits and stop polling first")
            .disabled(blocked || self.drafts.len() >= rustman_iot_application::MAX_POINT_LISTS)
            .on_click(cx.listener(|_, _, _, cx| cx.emit(PointListEvent::Import)))
    }

    pub(crate) fn exchange_scope(&self, cx: &App) -> Result<PointExchangeScope, String> {
        if self.running || self.writing || self.preview.is_some() || self.editor {
            return Err("Stop acquisition and apply the point editor before exchanging definitions".into());
        }
        Ok(PointExchangeScope { protocol: self.protocol.clone(), drafts: self.drafts.clone(),
            revision: self.scope_revision, selected_points: self.selected_points.clone(), selected: self.selected,
            name: self.value("list", cx), interval: self.value("interval", cx) })
    }

    pub(crate) fn export_document(&mut self, cx: &mut Context<Self>) -> Result<ClientPointDocument, String> {
        self.exchange_scope(cx)?;
        self.capture_list(cx)?;
        let i = self.selected.ok_or("Select a client point list to export")?;
        let document = ClientPointDocument::from_list(&self.drafts[i]);
        document.validate()?;
        Ok(document)
    }

    pub(crate) fn replace_imported_lists(&mut self, lists: Vec<PointList>, window: &mut Window, cx: &mut Context<Self>) {
        self.stop(cx);
        self.selected_points.clear();
        self.selected = Some(lists.len() - 1);
        self.drafts = lists;
        self.samples.clear();
        self.trend.clear();
        self.editor = false;
        self.load_list_fields(window, cx);
        self.message = "Imported definitions are inactive. Save to persist; read or poll explicitly.".into();
        self.refresh(cx);
    }

    pub(super) fn exchange_buttons(&self, cx: &Context<Self>) -> impl IntoElement {
        let blocked = self.table.read(cx).delegate().editing.is_some() || self.running || self.writing || self.preview.is_some() || self.editor;
        h_flex().gap_1().flex_wrap()
            .when(rustman_iot_application::batch_write::supports_point_batch(&self.protocol), |row| row.child(Button::new("points-batch-write").small().label(tr("Batch write / report"))
                .tooltip("Select 1..16 scalar points; stop acquisition, preview and confirm. FINS/MC experimental: canonical D words, uint16/int16 only.")
                .on_click(cx.listener(|_, _, _, cx| cx.emit(PointListEvent::BatchWrite)))))
            .child(Button::new("client-points-paste").small().label(tr("Paste rows"))
                .tooltip("Append CSV or spreadsheet TSV definitions after validation and preview; never writes device values")
                .disabled(blocked || self.selected.is_none())
                .on_click(cx.listener(|_, _, _, cx| cx.emit(PointListEvent::Paste))))
            .child(Button::new("client-values-export").small().label(tr("Values"))
                .tooltip("Freeze acquired values for baseline comparison or CSV/JSON export; no reads")
                .disabled(self.selected.is_none_or(|i| self.drafts[i].points.is_empty()))
                .on_click(cx.listener(|_, _, _, cx| cx.emit(PointListEvent::ExportValues))))
            .child(self.import_button(cx))
            .children([PointTableFormat::Csv, PointTableFormat::Json].into_iter().map(|format| {
                Button::new(gpui_kit::ElementId::Name(format!("client-points-export-{}", format.extension()).into())).small().label(format.label())
                    .tooltip(format!("Export applied client definitions as {}; no live values or endpoint", format.label()))
                    .disabled(blocked || self.selected.is_none())
                    .on_click(cx.listener(move |_, _, _, cx| cx.emit(PointListEvent::Export(format))))
            }))
    }

    pub(crate) fn replace_pasted_lists(&mut self, lists: Vec<PointList>, window: &mut Window, cx: &mut Context<Self>) {
        self.scope_revision = self.scope_revision.wrapping_add(1);
        self.drafts = lists;
        self.selected_points.clear();
        self.search.update(cx, |input, cx| input.set_value("", window, cx));
        self.load_list_fields(window, cx);
        self.message = "Definitions appended. Save to persist; read or poll explicitly.".into();
        self.refresh(cx);
        self.table.read(cx).focus_handle(cx).focus(window, cx);
    }
}
