use super::*;
use gpui_kit::component::{
    dialog::DialogButtonProps,
    label::Label,
    menu::{DropdownMenu, PopupMenuItem},
    select::Select,
    table::{Column, DataTable, TableDelegate},
    WindowExt,
};
use rustman_application::requests::{table_exchange, AuthoredRow, RequestTable};

struct TablePreview {
    rows: Vec<AuthoredRow>,
}
impl TableDelegate for TablePreview {
    fn columns_count(&self, _: &App) -> usize {
        4
    }
    fn rows_count(&self, _: &App) -> usize {
        self.rows.len()
    }
    fn column(&self, index: usize, _: &App) -> Column {
        let (id, name, width) = [
            ("key", "Key", 160.),
            ("value", "Value", 210.),
            ("enabled", "Enabled", 85.),
            ("description", "Description", 250.),
        ][index];
        Column::new(id, name)
            .width(px(width))
            .resizable(true)
            .movable(false)
    }
    fn render_td(
        &mut self,
        row: usize,
        column: usize,
        _: &mut Window,
        _: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let row = &self.rows[row];
        let text = match column {
            0 => &row.key,
            1 => &row.value,
            2 => {
                if row.enabled {
                    "true"
                } else {
                    "false"
                }
            }
            _ => &row.description,
        };
        Label::new(
            text.replace('\r', "\\r")
                .replace('\n', "\\n")
                .replace('\t', "\\t"),
        )
        .text_sm()
    }
}

impl RustmanAppView {
    pub(super) fn request_table_actions(
        &self,
        kind: KeyValueKind,
        disabled: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        use gpui_kit::component::Disableable;
        let owner = cx.entity();
        Button::new(("request-table-actions", kind as usize))
            .xsmall()
            .ghost()
            .icon(IconName::Ellipsis)
            .disabled(disabled)
            .tooltip(tr("Table actions"))
            .accessibility_label(tr("Table actions"))
            .dropdown_menu_with_anchor(
                Anchor::TopRight,
                workspace_menu(self.focus_handle.clone(), move |menu, _, _| {
                    let paste = owner.clone();
                    let mut menu = menu.item(
                        PopupMenuItem::new(tr("Paste table..."))
                            .icon(IconName::Copy)
                            .on_click(move |_, _, cx| {
                                paste.update(cx, |this, cx| this.paste_request_table(kind, cx));
                            }),
                    );
                    for (title, delimiter, export) in [
                        ("Copy as CSV", b',', false),
                        ("Copy as TSV", b'\t', false),
                        ("Export CSV...", b',', true),
                        ("Export TSV...", b'\t', true),
                    ] {
                        let owner = owner.clone();
                        menu = menu.item(PopupMenuItem::new(title).on_click(move |_, _, cx| {
                            owner.update(cx, |this, cx| {
                                this.export_request_table(kind, delimiter, export, cx)
                            });
                        }));
                    }
                    menu
                }),
            )
    }

    fn request_table_owner(&self, kind: KeyValueKind) -> Option<String> {
        match kind {
            KeyValueKind::GraphqlHeaders => self
                .graphql
                .drafts
                .get(self.graphql.active_draft_index)?
                .request_id
                .clone(),
            _ => self
                .rest
                .active_request_id
                .parse::<uuid::Uuid>()
                .ok()
                .map(|id| id.to_string()),
        }
    }

    fn export_request_table(
        &mut self,
        kind: KeyValueKind,
        delimiter: u8,
        export: bool,
        cx: &mut Context<Self>,
    ) {
        let rows = self.collect_authored_rows(kind, cx);
        match table_exchange::encode(&rows, delimiter) {
            Ok(content) if export => self.prompt_write_bytes_file(
                content.into_bytes(),
                format!(
                    "rustman-request-table.{}",
                    if delimiter == b',' { "csv" } else { "tsv" }
                ),
                "export",
                "request table",
                cx,
            ),
            Ok(content) => {
                cx.write_to_clipboard(ClipboardItem::new_string(content));
                self.set_local_toast_message(
                    "Copied table with descriptions and enabled states",
                    cx,
                );
            }
            Err(error) => self.set_local_error_message(error, cx),
        }
    }

    fn paste_request_table(&mut self, kind: KeyValueKind, cx: &mut Context<Self>) {
        let Some(request_id) = self.request_table_owner(kind) else {
            self.set_local_error_message("Select a request before pasting a table", cx);
            return;
        };
        let workspace = self.workspaces.identity();
        let original = self.collect_authored_rows(kind, cx);
        self.open_definition_paste("Paste request table", "Include key and value column headers. Optional enabled and description columns are preserved. Review before appending or replacing rows.", "key\tvalue\tenabled\tdescription\nquery\tvalue\ttrue\tDescription", move |this, text, delimiter, cx| {
            if this.workspaces.identity() != workspace || this.request_table_owner(kind).as_deref() != Some(&request_id) || this.collect_authored_rows(kind, cx) != original {
                return Err("Request or table changed; reopen Paste table".into());
            }
            let rows = table_exchange::parse(text, delimiter)?;
            this.review_request_table(kind, request_id.clone(), original.clone(), rows, cx);
            Ok(())
        }, cx);
    }

    fn review_request_table(
        &self,
        kind: KeyValueKind,
        request_id: String,
        original: Vec<AuthoredRow>,
        rows: Vec<AuthoredRow>,
        cx: &mut Context<Self>,
    ) {
        let workspace = self.workspaces.identity();
        let parent = cx.entity();
        self.defer_dialog_open(None, cx, move |window, cx| {
            let table = cx.new(|cx| TableState::new(TablePreview { rows: rows.clone() }, window, cx));
            let mode = cx.new(|cx| SelectState::new(vec!["Append rows", "Replace table"], Some(IndexPath::default().row(0)), window, cx));
            let error = cx.new(|_| String::new());
            let request_id = request_id.clone();
            window.open_alert_dialog(cx, move |dialog, window, cx| {
                let layout = ui_layout::DialogLayout::new(window.viewport_size(), px(820.));
                let parent = parent.clone(); let workspace = workspace.clone(); let request_id = request_id.clone();
                let original = original.clone(); let rows = rows.clone(); let mode = mode.clone(); let error = error.clone();
                let message = error.read(cx).clone();
                layout.frame(dialog).title(tr("Review request table"))
                    .child(layout.pane(px(340.)).gap_2()
                        .child(Label::new(format!("{} incoming rows; {} current rows. Multiline cells are shown with escaped line breaks.", rows.len(), original.len())).text_sm().whitespace_normal())
                        .child(div().w_full().h(ui_layout::FORM_CONTROL_HEIGHT).flex_shrink_0().child(Select::new(&mode).w_full()))
                        .child(div().w_full().flex_1().min_h_0().min_w_0().overflow_hidden().child(DataTable::new(&table).bordered(true).stripe(false)))
                        .when(!message.is_empty(), |pane| pane.child(Label::new(message).whitespace_normal().text_color(cx.theme().danger))))
                    .confirm().button_props(DialogButtonProps::default().show_cancel(true).ok_text(tr("Apply rows")))
                    .on_ok(move |_, window, cx| {
                        let append = mode.read(cx).selected_value() == Some(&"Append rows");
                        let result = parent.update(cx, |this, cx| {
                            if this.workspaces.frozen || this.workspaces.identity() != workspace || this.request_table_owner(kind).as_deref() != Some(&request_id) || this.collect_authored_rows(kind, cx) != original {
                                return Err("Request or table changed; reopen Paste table".to_string());
                            }
                            let mut next = if append { original.clone() } else { Vec::new() };
                            next.extend(rows.clone());
                            if next.len() > table_exchange::MAX_TABLE_ROWS { return Err(format!("Table exceeds {} rows", table_exchange::MAX_TABLE_ROWS)); }
                            this.apply_request_table(kind, request_id.clone(), next, window, cx)
                        });
                        match result { Ok(()) => true, Err(message) => { error.update(cx, |value, cx| { *value = message; cx.notify(); }); window.refresh(); false } }
                    })
            });
        });
    }

    fn apply_request_table(
        &mut self,
        kind: KeyValueKind,
        request_id: String,
        rows: Vec<AuthoredRow>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let table = match kind {
            KeyValueKind::Params => RequestTable::Parameters,
            KeyValueKind::Headers | KeyValueKind::GraphqlHeaders => RequestTable::Headers,
            KeyValueKind::BodyForm => RequestTable::Form,
            KeyValueKind::Variables => RequestTable::Variables,
        };
        // Validate the full replacement before command admission or editor mutation.
        let request = self
            .snapshot
            .sidebar
            .requests
            .iter()
            .find(|r| r.id == request_id)
            .ok_or("Request changed; reopen Paste table")?;
        let mut definition = request.definition.clone();
        let mut authoring = self
            .snapshot
            .request_authoring
            .get(&request_id)
            .cloned()
            .unwrap_or_default();
        authoring
            .apply_rows(&mut definition, table, rows.clone())
            .map_err(|error| error.to_string())?;
        let intent = if matches!(kind, KeyValueKind::GraphqlHeaders) {
            let (_, update) = self
                .active_graphql_request_update(cx)
                .ok_or("GraphQL request changed")?;
            GuiIntent::SetAuthoredGraphqlRequest {
                request_id,
                update: Box::new(update),
                headers: rows.clone(),
            }
        } else {
            GuiIntent::SetAuthoredRequestRows {
                request_id,
                table,
                rows: rows.clone(),
            }
        };
        if !self.queue_gui_intent(intent, cx) {
            return Err("Table update was not admitted; the original table is retained".into());
        }
        let items = rows
            .iter()
            .map(|r| KeyValueItem {
                key: r.key.clone(),
                value: r.value.clone(),
                enabled: r.enabled,
            })
            .collect::<Vec<_>>();
        let mut editors = build_key_value_item_editor_rows(&items, window, cx);
        let descriptions = rows.into_iter().map(|r| r.description).collect::<Vec<_>>();
        super::snapshot_sync::hydrate_row_descriptions(&mut editors, &descriptions, window, cx);
        let state = KeyValueEditorState { rows: editors };
        match kind {
            KeyValueKind::Params => self.rest.params_editor = state,
            KeyValueKind::Headers => self.rest.headers_editor = state,
            KeyValueKind::BodyForm => self.rest.body_form_editor = state,
            KeyValueKind::Variables => self.rest.variables_editor = state,
            KeyValueKind::GraphqlHeaders => {
                self.graphql.headers_editor = state;
                self.graphql.request_headers = items;
                self.sync_graphql_tables(cx);
                self.graphql.schema_lifecycle.invalidate();
            }
        }
        self.wire_key_value_editor_inputs(kind, self.key_value_request_context_id(kind), cx);
        self.set_local_toast_message("Applied table rows to the request draft", cx);
        cx.notify();
        Ok(())
    }
}
