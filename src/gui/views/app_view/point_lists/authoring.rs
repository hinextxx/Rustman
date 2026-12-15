use super::*;
use crate::gui::session::modbus::ModbusTransport;

#[derive(Clone, Debug)]
pub(crate) enum PointNavigation {
    New,
    List(String),
    OpenList(String),
    OpenPoint(String, String),
    OpenMonitor(String),
    Protocol(IndustrialMode),
    Transport(ModbusTransport),
    CloseEditor,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PointAuthoringScope {
    revision: u64,
    protocol: ProtocolId,
    drafts: Vec<PointList>,
    selected: Option<usize>,
    editor: bool,
    editing: Option<String>,
    fields: Vec<String>,
    flags: [bool; 4],
}

impl PointListsView {
    pub(crate) fn authoring_scope(&self, cx: &App) -> Result<PointAuthoringScope, String> {
        if self.table.read(cx).delegate().editing.is_some() {
            return Err("Submit or cancel the current cell before navigating".into());
        }
        if self.running || self.writing || self.preview.is_some() {
            return Err("Stop acquisition and dismiss the write preview before changing definitions".into());
        }
        Ok(PointAuthoringScope { revision: self.scope_revision, protocol: self.protocol.clone(),
            drafts: self.drafts.clone(), selected: self.selected, editor: self.editor,
            editing: self.editing.clone(),
            fields: ["list", "interval", "name", "target", "count", "type", "unit", "scale", "offset", "write"]
                .iter().map(|key| self.value(key, cx)).collect(),
            flags: [self.one_based, self.byte_swap, self.low_word_first, self.verify] })
    }

    pub(crate) fn has_unapplied_edits(&self, cx: &App) -> bool {
        self.selected.is_some_and(|i| self.editor || self.value("list", cx) != self.drafts[i].name
            || self.value("interval", cx) != self.drafts[i].interval_ms.to_string())
    }

    fn authoring_candidate(&self, cx: &App) -> Result<Vec<PointList>, String> {
        let Some(i) = self.selected else { return Ok(self.drafts.clone()); };
        let point = if self.editor { Some(self.edited_point(cx)?) } else { None };
        point_management::apply_form(&self.drafts, &self.drafts[i].id, self.value("list", cx),
            self.value("interval", cx).parse().map_err(|_| "Invalid poll interval")?, point, self.editing.as_deref())
    }

    pub(super) fn apply_authoring(&mut self, cx: &App) -> Result<(), String> {
        self.drafts = self.authoring_candidate(cx)?;
        Ok(())
    }

    pub(crate) fn navigate(&mut self, action: &PointNavigation, apply: bool,
        window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        self.authoring_scope(cx)?;
        let mut candidate = if apply { self.authoring_candidate(cx)? } else { self.drafts.clone() };
        let selected = match action {
            PointNavigation::New => {
                candidate = point_management::create_list(&candidate, self.protocol.clone(), uuid::Uuid::new_v4().to_string())?;
                Some(candidate.len() - 1)
            }
            PointNavigation::List(id) => Some(candidate.iter().position(|l| &l.id == id && l.protocol == self.protocol)
                .ok_or("Point list no longer exists")?),
            PointNavigation::OpenList(id) | PointNavigation::OpenPoint(id, _) => Some(candidate.iter().position(|l| &l.id == id)
                .ok_or("Point list no longer exists")?),
            _ => self.selected,
        };
        if let PointNavigation::OpenPoint(_, point) = action {
            if !selected.is_some_and(|i| candidate[i].points.iter().any(|p| &p.id == point)) {
                return Err("Point no longer exists; reopen Quick Open".into());
            }
        }
        self.stop(cx);
        self.drafts = candidate;
        self.selected = selected;
        if matches!(action, PointNavigation::OpenList(_) | PointNavigation::OpenPoint(_, _)) {
            self.protocol = self.drafts[selected.ok_or("Point list no longer exists")?].protocol.clone();
        }
        self.selected_points.clear();
        self.editor = false;
        self.editing = None;
        self.samples.clear();
        self.write_feedback.clear();
        self.trend.clear();
        self.load_list_fields(window, cx);
        if matches!(action, PointNavigation::OpenPoint(_, _)) {
            self.search.update(cx, |input, cx| input.set_value("", window, cx));
        }
        self.message = "Local definitions are inactive. Save explicitly to persist.".into();
        self.refresh(cx);
        if let PointNavigation::OpenPoint(_, point) = action {
            self.table.update(cx, |table, cx| {
                if let Some(index) = table.delegate().rows.iter().position(|row| &row.point.id == point) {
                    table.scroll_to_row(index, cx);
                    table.scroll_to_col(2, cx);
                }
            });
        }
        Ok(())
    }

    pub(super) fn new_list_button(&self, id: &'static str, cx: &Context<Self>) -> Button {
        Button::new(id).small().icon(IconName::Plus).label(tr("New list"))
            .disabled(self.table.read(cx).delegate().editing.is_some() || self.running || self.writing || self.preview.is_some() || self.drafts.len() >= rustman_iot_application::MAX_POINT_LISTS)
            .on_click(cx.listener(|_, _, _, cx| cx.emit(PointListEvent::Navigate(PointNavigation::New))))
    }
}
