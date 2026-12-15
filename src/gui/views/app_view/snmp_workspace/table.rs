use super::*;
use gpui_kit::component::{
    label::Label,
    menu::{PopupMenu, PopupMenuItem},
    table::{Column, TableDelegate},
};
use rustman_iot_api::snmp::SnmpBinding;

pub(super) struct Observations {
    pub rows: Vec<SnmpBinding>,
}
impl TableDelegate for Observations {
    fn render_empty(
        &mut self,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .gap_2()
            .text_color(cx.theme().muted_foreground)
            .child(Icon::new(IconName::Inbox).size_8())
            .child(Label::new(tr("No SNMP observations")).text_sm())
            .child(
                Label::new("Prepare an endpoint, then Read. No request runs automatically.")
                    .text_xs(),
            )
    }
    fn columns_count(&self, _: &App) -> usize {
        4
    }
    fn rows_count(&self, _: &App) -> usize {
        self.rows.len()
    }
    fn column(&self, index: usize, _: &App) -> Column {
        let (id, label, width) = [
            ("oid", "Numeric OID", 290.),
            ("kind", "Wire type", 150.),
            ("value", "Observed value", 380.),
            ("received", "Received (Unix ms)", 180.),
        ][index];
        Column::new(id, label)
            .width(px(width))
            .movable(false)
            .selectable(false)
    }
    fn render_td(
        &mut self,
        row: usize,
        col: usize,
        _: &mut Window,
        _: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let row = &self.rows[row];
        let text = match col {
            0 => row.oid.clone(),
            1 => format!("{:?}", row.kind),
            2 => crate::gui::industrial::display_data_value(&row.value).to_string(),
            _ => row.received_unix_ms.to_string(),
        };
        let preview = if text.chars().count() > 256 {
            format!("{}...", text.chars().take(256).collect::<String>())
        } else {
            text
        };
        Label::new(preview).text_xs().truncate()
    }
    fn context_menu(
        &mut self,
        row: usize,
        menu: PopupMenu,
        window: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> PopupMenu {
        let Some(row) = self.rows.get(row) else {
            return menu;
        };
        // Establish the menu focus before the deferred accessibility prepaint.
        window.focus(&menu.focus_handle(cx), cx);
        let oid = row.oid.clone();
        let json = serde_json::to_string_pretty(row).ok();
        menu.item(
            PopupMenuItem::new(tr("Copy numeric OID")).on_click(move |_, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(oid.clone()))
            }),
        )
        .item(
            PopupMenuItem::new(tr("Copy exact observed binding")).on_click(move |_, _, cx| {
                if let Some(json) = &json {
                    cx.write_to_clipboard(ClipboardItem::new_string(json.clone()));
                }
            }),
        )
    }
}
