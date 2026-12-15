use super::*;
use super::super::industrial_actions::industrial_value_text;
use gpui_kit::component::table::{Column, ColumnFixed, TableDelegate};
use std::collections::HashSet;

use crate::gui::session::IndustrialSimulatorPointDraft;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum IndustrialTableView {
    #[default]
    Definitions,
    LiveValues,
}

pub(crate) struct IndustrialSimulatorPointTableDelegate {
    owner: Option<WeakEntity<RustmanAppView>>,
    selection: HashSet<String>,
    simulation_available: bool,
    live: std::collections::HashMap<String, rustman_iot_api::simulation::SimulationPointSnapshot>,
    rows: Vec<IndustrialSimulatorPointDraft>,
    visible_ids: Vec<String>,
    filter: rustman_iot_application::definitions::projection::Filter,
    columns: Vec<Column>,
    view: IndustrialTableView,
    pub(in crate::gui::views::app_view) editing: Option<(String, &'static str, Entity<super::super::point_cell::PointCellEditor>)>,
    pub(in crate::gui::views::app_view) details_open: bool,
}

impl IndustrialSimulatorPointTableDelegate {
    pub(crate) fn new(rows: Vec<IndustrialSimulatorPointDraft>, simulation_available: bool) -> Self {
        Self {
            owner: None,
            selection: HashSet::new(),
            simulation_available,
            live: Default::default(),
            visible_ids: rows.iter().map(|point| point.id.clone()).collect(),
            filter: Default::default(),
            rows,
            columns: vec![
                column("device", "Device", 125.),
                column("name", "Name", 150.),
                column("target", "Address / Target", 220.),
                column("type", "Type", 180.),
                column("value", "Initial Value", 190.),
                column("observed", "Current value", 220.),
                column("phase", "Simulation", 95.),
                column("access", "Remote access", 200.),
            ],
            view: IndustrialTableView::Definitions,
            editing: None,
            details_open: false,
        }
    }

    pub(crate) fn with_owner(mut self, owner: WeakEntity<RustmanAppView>) -> Self {
        self.owner = Some(owner);
        self
    }

    pub(crate) fn set_selection(&mut self, selection: HashSet<String>) {
        self.selection = selection;
    }

    pub(crate) fn set_rows(&mut self, rows: Vec<IndustrialSimulatorPointDraft>, simulation_available: bool) {
        self.editing = None;
        self.simulation_available = simulation_available;
        self.selection.retain(|id| rows.iter().any(|point| &point.id == id));
        self.rows = rows;
        self.visible_ids = self.filter.ids(&self.rows);
        self.live.clear();
    }

    pub(crate) fn set_filter(&mut self, filter: rustman_iot_application::definitions::projection::Filter) {
        self.filter = filter;
        self.visible_ids = self.filter.ids(&self.rows);
    }
    pub(crate) fn visible_ids(&self) -> &[String] { &self.visible_ids }
    pub(crate) fn visible_id(&self, index: usize) -> Option<&str> { self.visible_ids.get(index).map(String::as_str) }
    pub(crate) fn visible_position(&self, id: &str) -> Option<usize> { self.visible_ids.iter().position(|candidate| candidate == id) }
    pub(crate) fn source_to_visible(&self, index: usize) -> Option<usize> { self.rows.get(index).and_then(|point| self.visible_position(&point.id)) }
    pub(crate) fn hidden_selected(&self) -> usize { self.selection.iter().filter(|id| !self.visible_ids.contains(id)).count() }

    pub(crate) fn set_live(&mut self, snapshot: &rustman_iot_api::simulation::SimulationSnapshot) {
        self.live = snapshot.points.iter().map(|p| (p.point_id.clone(), p.clone())).collect();
    }
    pub(crate) fn clear_live(&mut self) { self.live.clear(); }
    pub(crate) fn is_live_view(&self) -> bool { self.view == IndustrialTableView::LiveValues }
    pub(crate) fn set_view(&mut self, view: IndustrialTableView) { self.view = view; }
    pub(crate) fn last_column_index(&self) -> usize {
        match self.view {
            IndustrialTableView::LiveValues => 7,
            IndustrialTableView::Definitions if self.simulation_available => 8,
            IndustrialTableView::Definitions => 6,
        }
    }
    fn cell(&self, row: &IndustrialSimulatorPointDraft, field: &'static str, value: String,
        cx: &App) -> AnyElement {
        if let Some((id, key, edit)) = &self.editing {
            if id == &row.id && *key == field { return edit.clone().into_any_element(); }
        }
        let owner = self.owner.clone();
        let point = row.clone();
        let edit_value = if field == "live" {
            self.live.get(&row.id).and_then(|p| p.observed.as_ref())
                .map(super::super::industrial_actions::inline_cells::service_edit_value)
                .unwrap_or_default()
        } else { value.clone() };
        let disabled = owner.as_ref().and_then(|o| o.upgrade()).is_none_or(|owner| {
            let view = owner.read(cx);
            if field == "live" {
                let sim = &view.local_services.simulation;
                view.industrial.service_pending || sim.pending || sim.snapshot.as_ref().is_none_or(|s| {
                    s.requires_restart || !s.points.iter().any(|p| p.point_id == row.id && matches!(p.phase,
                        rustman_iot_api::simulation::SimulationPhase::Ready | rustman_iot_api::simulation::SimulationPhase::Paused |
                        rustman_iot_api::simulation::SimulationPhase::Completed))
                })
            } else {
                view.modbus_transport_locked(true) || (field == "access" && !super::capabilities::editable_access(view.local_services.active_industrial_kind))
            }
        });
        Button::new(SharedString::from(format!("service-cell-{}-{field}", row.id)))
            .xsmall().ghost().w_full().label(if field == "access" { tr(&value).to_owned() } else { value }).disabled(disabled)
            .tooltip(if field == "access" {
                self.owner.as_ref().and_then(|o| o.upgrade()).map_or("Service access policy", |owner|
                    tr(super::capabilities::service_limits(owner.read(cx).local_services.active_industrial_kind)))
            } else if field == "live" {
                "Set the service's local runtime value (Enter), not a remote device. Saved seed is unchanged; peer notification depends on the protocol."
            } else { "Edit saved configuration only; Enter applies to draft, Save persists. No remote write is sent." })
            .on_click(move |_, window, cx| { if let Some(owner) = &owner { let _ = owner.update(cx, |this, cx| {
                this.edit_service_cell(point.clone(), field, edit_value.clone(), window, cx);
            }); } }).into_any_element()
    }

}

fn column(key: &'static str, label: &'static str, width: f32) -> Column {
    Column::new(key, label)
        .width(px(width))
        .movable(false)
        .selectable(false)
}

impl TableDelegate for IndustrialSimulatorPointTableDelegate {
    fn columns_count(&self, _cx: &App) -> usize {
        if self.view == IndustrialTableView::LiveValues {
            return 8;
        }
        if self.simulation_available { self.columns.len() + 1 } else { self.columns.len() - 1 }
    }

    fn rows_count(&self, _cx: &App) -> usize {
        self.visible_ids.len()
    }

    fn column(&self, col_ix: usize, _cx: &App) -> Column {
        if col_ix == 0 {
            return column("checked", "", 36.).fixed(ColumnFixed::Left);
        }
        let col_ix = col_ix - 1;
        if self.view == IndustrialTableView::LiveValues {
            return [
                column("device", "Device", 125.),
                column("name", "Name", 150.),
                column("observed", "Current value", 220.),
                column("phase", "Phase", 100.),
                column("applied", "Last applied", 135.),
                column("outcome", "Outcome", 105.),
                column("skipped", "Skipped", 80.),
            ][col_ix].clone();
        }
        let col_ix = if !self.simulation_available && col_ix == 5 { 7 } else { col_ix };
        let column = self.columns[col_ix].clone();
        if self.editing.as_ref().is_some_and(|(_, field, _)|
            *field == ["device", "name", "target", "type", "value", "live", "phase", "access"][col_ix]) {
            column.width(px(280.))
        } else { column }
    }

    fn render_th(&mut self, col_ix: usize, _window: &mut Window, cx: &mut Context<gpui_kit::component::table::TableState<Self>>) -> impl IntoElement {
        if col_ix == 0 {
            let owner = self.owner.clone();
            let all = !self.visible_ids.is_empty() && self.visible_ids.iter().all(|id| self.selection.contains(id));
            return Checkbox::new("industrial-points-check-all").checked(all)
                .accessibility_label(tr("Select visible point definitions"))
                .tooltip(format!("{} selected; toggle visible points", self.selection.len()))
                .disabled(self.visible_ids.is_empty())
                .on_click(move |checked, _, cx| {
                    cx.stop_propagation();
                    if let Some(owner) = &owner { let _ = owner.update(cx, |this, cx| {
                        this.set_visible_industrial_points_checked(*checked, cx);
                    }); }
                }).into_any_element();
        }
        div().child(tr(&self.column(col_ix, cx).name).to_owned()).into_any_element()
    }

    fn context_menu(&mut self, row: usize, menu: gpui_kit::component::menu::PopupMenu,
        window: &mut Window, cx: &mut Context<gpui_kit::component::table::TableState<Self>>) -> gpui_kit::component::menu::PopupMenu {
        let Some(id) = self.visible_id(row).map(str::to_string) else { return menu; };
        // Focus before the deferred menu is prepainted, not midway through the a11y frame.
        window.focus(&menu.focus_handle(cx), cx);
        let locked = self.owner.as_ref().and_then(|o| o.upgrade()).is_none_or(|o| o.read(cx).modbus_transport_locked(true));
        let mut menu = menu;
        for (label, action) in [("Advanced point settings", "details"), ("Copy point definition", "copy"), ("Delete point definition...", "delete")] {
            let owner = self.owner.clone(); let id = id.clone();
            menu = menu.item(PopupMenuItem::new(label).disabled(self.editing.is_some() || (locked && action != "details"))
                .on_click(move |_, window, cx| { if let Some(owner) = &owner { let _ = owner.update(cx, |this, cx| {
                    this.service_row_action(&id, action, window, cx);
                }); } }));
        }
        menu
    }

    fn render_td(
        &mut self,
        row_ix: usize,
        col_ix: usize,
        _window: &mut Window,
        cx: &mut Context<gpui_kit::component::table::TableState<Self>>,
    ) -> impl IntoElement {
        let id = &self.visible_ids[row_ix];
        let row = self.rows.iter().find(|point| &point.id == id).expect("projection references current definitions");
        if col_ix == 0 {
            let owner = self.owner.clone();
            let id = row.id.clone();
            return Checkbox::new(SharedString::from(format!("industrial-point-check-{id}")))
                .checked(self.selection.contains(&id))
                .accessibility_label(tr("Select {name}").replace("{name}", &row.name))
                .on_click(move |checked, _, cx| {
                    cx.stop_propagation();
                    if let Some(owner) = &owner { let _ = owner.update(cx, |this, cx| {
                        this.set_industrial_point_checked(&id, *checked, cx);
                    }); }
                }).into_any_element();
        }
        let col_ix = col_ix - 1;
        if self.view == IndustrialTableView::LiveValues {
            let live = self.live.get(&row.id);
            let value = match col_ix {
                0 => row.device_id.clone(),
                1 => row.name.clone(),
                2 => live.and_then(|p| p.observed.as_ref()).map_or_else(|| "--".into(), industrial_value_text),
                3 => live.map_or_else(|| tr("Stopped").to_owned(), |p| tr(&format!("{:?}", p.phase)).to_owned()),
                4 => live.and_then(|p| p.last_applied.as_ref()).map_or_else(|| "--".into(), industrial_value_text),
                5 => live.and_then(|p| p.update_outcome).map_or_else(|| "--".into(), |outcome| format!("{:?}", outcome)),
                6 => live.map_or_else(|| "--".into(), |p| p.skipped.to_string()),
                _ => String::new(),
            };
            if col_ix == 2 { return self.cell(row, "live", value, cx); }
            return div()
                .size_full()
                .flex()
                .items_center()
                .text_xs()
                .text_color(if row.enabled { cx.theme().foreground } else { cx.theme().muted_foreground })
                .child(value).into_any_element();
        }
        let col_ix = if !self.simulation_available && col_ix == 5 { 7 } else { col_ix };
        let value = match col_ix {
            0 => row.device_id.clone(),
            1 => row.name.clone(),
            2 => row.target.clone(),
            3 => row.data_type.clone(),
            4 => row.value.clone(),
            5 => self.live.get(&row.id).and_then(|p| p.observed.as_ref()).map_or_else(|| "--".into(), industrial_value_text),
            6 => self.live.get(&row.id).map_or_else(|| tr("Stopped").to_owned(), |p| tr(&format!("{:?}", p.phase)).to_owned()),
            7 if row.writable => "Read / Write".to_string(),
            7 => "Read only".to_string(),
            _ => String::new(),
        };
        if let Some(field) = match col_ix {
            0 => Some("device"), 1 => Some("name"), 2 => Some("target"), 3 => Some("type"),
            4 => Some("value"), 5 => Some("live"), 7 => Some("access"), _ => None,
        } { return self.cell(row, field, value, cx); }
        div()
            .size_full()
            .flex()
            .items_center()
            .text_xs()
            .text_color(if row.enabled {
                cx.theme().foreground
            } else {
                cx.theme().muted_foreground
            })
            .when(col_ix == 2, |this| this.font_family("monospace"))
            .child(value).into_any_element()
    }
}
