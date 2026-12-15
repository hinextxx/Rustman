use super::*;
use gpui_kit::component::table::{Column, TableDelegate};

#[derive(Clone)]
pub(crate) struct ResponseHeaderRow {
    pub key: String,
    pub value: String,
}

pub(crate) struct ResponseHeadersTableDelegate {
    rows: Vec<ResponseHeaderRow>,
    columns: Vec<Column>,
    filter: String,
    visible: Vec<usize>,
}

impl ResponseHeadersTableDelegate {
    pub(crate) fn new(rows: Vec<ResponseHeaderRow>) -> Self {
        Self::with_labels(rows, "Header", "Value")
    }

    pub(crate) fn with_labels(
        rows: Vec<ResponseHeaderRow>,
        key_label: &'static str,
        value_label: &'static str,
    ) -> Self {
        let columns = vec![
            Column::new("header", key_label)
                .width(px(220.))
                .min_width(px(120.))
                .resizable(true)
                .movable(false)
                .selectable(false),
            Column::new("value", value_label)
                .width(px(320.))
                .min_width(px(160.))
                .resizable(true)
                .movable(false)
                .selectable(false),
        ];

        let visible = (0..rows.len()).collect();
        Self { rows, columns, filter: String::new(), visible }
    }

    pub(crate) fn set_rows(&mut self, rows: Vec<ResponseHeaderRow>) {
        self.rows = rows;
        self.apply_filter();
    }
}

impl ResponseHeadersTableDelegate {
    pub(crate) fn set_filter(&mut self, filter: &str) {
        self.filter = filter.to_string();
        self.apply_filter();
    }

    fn apply_filter(&mut self) {
        self.visible = self.rows.iter().enumerate()
            .filter(|(_, row)| row.key.contains(&self.filter) || row.value.contains(&self.filter))
            .map(|(index, _)| index).collect();
    }

    pub(crate) fn filter_counts(&self) -> (usize, usize) {
        (self.visible.len(), self.rows.len())
    }
}

impl TableDelegate for ResponseHeadersTableDelegate {
    fn context_menu(
        &mut self,
        row: usize,
        menu: gpui_kit::component::menu::PopupMenu,
        window: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> gpui_kit::component::menu::PopupMenu {
        let Some(data) = self.visible.get(row).and_then(|index| self.rows.get(*index)) else {
            return menu;
        };
        window.focus(&menu.focus_handle(cx), cx);
        let mut menu = menu;
        for (label, value) in [
            ("Copy name", data.key.clone()),
            ("Copy value", data.value.clone()),
            ("Copy row", format!("{}: {}", data.key, data.value)),
        ] {
            menu = menu.item(gpui_kit::component::menu::PopupMenuItem::new(tr(label))
                .icon(IconName::Copy)
                .on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(value.clone()))));
        }
        menu
    }

    fn columns_count(&self, _cx: &App) -> usize {
        2
    }

    fn rows_count(&self, _cx: &App) -> usize {
        self.visible.len()
    }

    fn column(&self, col_ix: usize, _cx: &App) -> Column {
        let mut column = self.columns[col_ix].clone();
        column.name = tr(&column.name).to_owned().into();
        column
    }

    fn render_td(
        &mut self,
        row_ix: usize,
        col_ix: usize,
        _window: &mut Window,
        cx: &mut Context<gpui_kit::component::table::TableState<Self>>,
    ) -> impl IntoElement {
        let row = &self.rows[self.visible[row_ix]];
        match col_ix {
            0 => div()
                .text_sm()
                .font_weight(gpui_kit::FontWeight::BOLD)
                .text_color(cx.theme().foreground)
                .child(row.key.clone()),
            1 => div().text_sm().text_color(cx.theme().foreground).child(row.value.clone()),
            _ => div(),
        }
    }
}
