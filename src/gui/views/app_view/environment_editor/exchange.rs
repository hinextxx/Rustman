//! Reviewed interchange changes only the captured environment draft.
use super::*;
use gpui_kit::component::{
    dialog::DialogButtonProps,
    menu::{DropdownMenu, PopupMenuItem},
    select::Select,
};
use rustman_application::environment::exchange as environment_exchange;

struct Preview(Vec<EnvironmentEntry>);
impl TableDelegate for Preview {
    fn columns_count(&self, _: &App) -> usize {
        3
    }
    fn rows_count(&self, _: &App) -> usize {
        self.0.len()
    }
    fn column(&self, index: usize, _: &App) -> Column {
        let (id, name, width) = [
            ("key", "Key", 220.),
            ("value", "Value", 430.),
            ("enabled", "Enabled", 85.),
        ][index];
        Column::new(id, name)
            .width(px(width))
            .movable(false)
            .resizable(true)
    }
    fn render_td(
        &mut self,
        row: usize,
        column: usize,
        _: &mut Window,
        _: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let row = &self.0[row];
        let text = match column {
            0 => row.key.as_str(),
            1 => row.value.as_str(),
            _ => {
                if row.enabled {
                    "true"
                } else {
                    "false"
                }
            }
        };
        Label::new(
            text.chars()
                .take(256)
                .collect::<String>()
                .replace('\r', "\\r")
                .replace('\n', "\\n")
                .replace('\t', "\\t"),
        )
        .text_sm()
    }
}

impl EnvironmentEditor {
    pub(super) fn exchange_actions(&self, cx: &Context<Self>) -> impl IntoElement {
        let state = cx.entity().downgrade();
        Button::new("environment-exchange")
            .small()
            .ghost()
            .label(tr("Table actions"))
            .icon(IconName::Ellipsis)
            .disabled(self.busy || self.draft.is_none())
            .dropdown_menu(move |menu, _, _| {
                let paste = state.clone();
                let mut menu = menu.item(PopupMenuItem::new(tr("Paste table...")).on_click(
                    move |_, _, cx| {
                        let _ = paste.update(cx, |this, cx| this.paste_table(cx));
                    },
                ));
                for (label, delimiter, export) in [
                    ("Copy as CSV", b',', false),
                    ("Copy as TSV", b'\t', false),
                    ("Export CSV...", b',', true),
                    ("Export TSV...", b'\t', true),
                ] {
                    let state = state.clone();
                    menu = menu.item(PopupMenuItem::new(label).on_click(move |_, _, cx| {
                        let _ =
                            state.update(cx, |this, cx| this.export_table(delimiter, export, cx));
                    }));
                }
                menu
            })
    }

    fn export_table(&mut self, delimiter: u8, export: bool, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(draft) = &self.draft else {
            return;
        };
        let content = match environment_exchange::encode(&draft.environment().entries, delimiter) {
            Ok(content) => content,
            Err(error) => {
                self.message = Some(error);
                cx.notify();
                return;
            }
        };
        if export {
            let _ = self.owner.update(cx, |parent, cx| {
                parent.prompt_write_bytes_file(
                    content.into_bytes(),
                    format!(
                        "rustman-environment.{}",
                        if delimiter == b',' { "csv" } else { "tsv" }
                    ),
                    "export",
                    "environment table",
                    cx,
                );
            });
        } else {
            cx.write_to_clipboard(ClipboardItem::new_string(content));
            let _ = self.owner.update(cx, |parent, cx| {
                parent.set_local_toast_message(
                    "Copied environment table, including plaintext values",
                    cx,
                )
            });
        }
    }

    fn paste_table(&self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(draft) = &self.draft else {
            return;
        };
        let original = draft.environment().entries.clone();
        let revision = draft.expected_revision();
        let state = cx.entity().downgrade();
        let workspace = self.workspace.clone();
        let _ = self.owner.update(cx, |parent, cx| {
            parent.open_definition_paste("Paste environment table", "Include key and value headers; enabled is optional. Variable names must be unique and nonempty. Review before changing the draft; Save remains separate.", "key\tvalue\tenabled\nBASE_URL\thttp://127.0.0.1:8000\ttrue", move |parent, text, delimiter, cx| {
                if parent.workspaces.frozen || parent.workspaces.identity().as_ref() != Some(&workspace) { return Err("Workspace changed; reopen Paste table".into()); }
                let state = state.upgrade().ok_or("Environment editor was closed")?;
                let current = state.read(cx);
                if current.busy || current.draft.as_ref().is_none_or(|draft| draft.expected_revision() != revision || draft.environment().entries != original) { return Err("Environment draft changed; reopen Paste table".into()); }
                let rows = environment_exchange::parse(text, delimiter)?;
                parent.review_environment_table(state.clone(), original.clone(), rows, cx);
                Ok(())
            }, cx);
        });
    }
}

impl RustmanAppView {
    fn review_environment_table(
        &self,
        state: Entity<EnvironmentEditor>,
        original: Vec<EnvironmentEntry>,
        rows: Vec<EnvironmentEntry>,
        cx: &mut Context<Self>,
    ) {
        let workspace = self.workspaces.identity();
        let parent = cx.entity().downgrade();
        self.defer_dialog_open(None, cx, move |window, cx| {
            let table = cx.new(|cx| TableState::new(Preview(rows.clone()), window, cx));
            let mode = cx.new(|cx| SelectState::new(vec!["Append rows", "Replace table"], Some(IndexPath::default()), window, cx));
            let error = cx.new(|_| String::new());
            let state = state.clone(); let original = original.clone(); let rows = rows.clone(); let workspace = workspace.clone(); let parent = parent.clone();
            window.open_alert_dialog(cx, move |dialog, window, cx| {
                let layout = ui_layout::DialogLayout::new(window.viewport_size(), px(850.));
                let state = state.clone(); let original = original.clone(); let rows = rows.clone(); let mode = mode.clone(); let error = error.clone(); let workspace = workspace.clone(); let parent = parent.clone();
                let message = error.read(cx).clone();
                layout.frame(dialog).title(tr("Review environment table"))
                    .child(layout.pane(px(340.)).gap_2()
                        .child(Label::new(format!("{} incoming rows; {} current rows. Preview cells are limited to 256 characters; line breaks are escaped. Apply retains original text.", rows.len(), original.len())).text_sm().whitespace_normal())
                        .child(div().h(ui_layout::FORM_CONTROL_HEIGHT).flex_shrink_0().w_full().child(Select::new(&mode).w_full()))
                        .child(div().flex_1().min_h_0().min_w_0().w_full().overflow_hidden().child(DataTable::new(&table).stripe(false)))
                        .when(!message.is_empty(), |view| view.child(Label::new(message).text_color(cx.theme().danger).whitespace_normal())))
                    .confirm().button_props(DialogButtonProps::default().show_cancel(true).ok_text(tr("Apply to draft")))
                    .on_ok(move |_, window, cx| {
                        let current = parent.upgrade().is_some_and(|parent| {
                            let parent = parent.read(cx);
                            !parent.workspaces.frozen && parent.workspaces.identity() == workspace
                        });
                        let result = state.update(cx, |state, cx| {
                            if !current || state.busy { return Err("Workspace changed or editor is busy".to_string()); }
                            let draft = state.draft.as_mut().ok_or("Environment editor is unavailable")?;
                            if draft.environment().entries != original { return Err("Environment draft changed; reopen Paste table".into()); }
                            environment_exchange::apply(draft, &rows, mode.read(cx).selected_value() == Some(&"Append rows"))?;
                            state.editing = None; state.message = None; state.confirm_close = false; state.refresh(cx);
                            Ok(())
                        });
                        match result { Ok(()) => true, Err(message) => { error.update(cx, |error, cx| { *error = message; cx.notify(); }); window.refresh(); false } }
                    })
            });
        });
    }
}
