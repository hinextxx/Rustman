//! Transactional key/value editing shared by request option dialogs.
use gpui_kit::component::input::{EditorState, Editor};
use super::*;
use gpui_kit::component::{checkbox::Checkbox, input::Textarea, Disableable};
use rustman_application::domain::request::InputRow;

pub(super) fn key_value_row(
    id: impl Into<ElementId>,
    row: &KeyValueEditorRow,
    description: bool,
    enabled: impl Fn(&bool, &mut Window, &mut App) + 'static,
    remove: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    h_flex()
        .id(id)
        .w_full()
        .min_w_0()
        .items_center()
        .flex_shrink_0()
        .gap_2()
        .px_2()
        .child(
            Checkbox::new("enabled")
                .checked(row.enabled)
                .on_click(enabled),
        )
        .child(Textarea::new(&row.key_input).w(px(200.)).min_w(px(120.)))
        .child(Textarea::new(&row.value_input).flex_1().min_w(px(120.)))
        .when(description, |this| {
            this.child(Textarea::new(&row.description_input).w(px(200.)))
        })
        .child(
            Button::new("remove")
                .small()
                .ghost()
                .icon(IconName::Delete)
                .tooltip(tr("Remove this row"))
                .on_click(remove),
        )
}

pub(super) struct InputRowsEditor {
    rows: Vec<(usize, KeyValueEditorRow)>,
    next_id: usize,
    json: Entity<EditorState>,
    json_mode: bool,
    error: Option<String>,
}

impl InputRowsEditor {
    pub(super) fn new(rows: &[InputRow], window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut this = Self {
            rows: Vec::new(),
            next_id: 0,
            json: cx.new(|cx| EditorState::new(window, cx).language("json")),
            json_mode: false,
            error: None,
        };
        this.replace_rows(rows.to_vec(), window, cx);
        this
    }

    fn replace_rows(&mut self, rows: Vec<InputRow>, window: &mut Window, cx: &mut Context<Self>) {
        self.rows.clear();
        for row in rows {
            self.push(row, window, cx);
        }
    }

    fn push(&mut self, row: InputRow, window: &mut Window, cx: &mut Context<Self>) {
        self.rows.push((
            self.next_id,
            KeyValueEditorRow {
                key_input: cx.new(|cx| {
                    TextareaState::new(window, cx).auto_grow(1, 3)
                        .localized_placeholder("Key", window, cx)
                        .default_value(row.key)
                }),
                value_input: cx.new(|cx| {
                    TextareaState::new(window, cx).auto_grow(1, 3)
                        .localized_placeholder("Value", window, cx)
                        .default_value(row.value)
                }),
                description_input: cx.new(|cx| TextareaState::new(window, cx).auto_grow(1, 3)),
                enabled: row.enabled,
            },
        ));
        self.next_id += 1;
    }

    pub(super) fn value(&self, cx: &App) -> Result<Vec<InputRow>, String> {
        let text = if self.json_mode {
            self.json.read(cx).value().to_string()
        } else {
            let rows: Vec<_> = self
                .rows
                .iter()
                .map(|(_, row)| InputRow {
                    enabled: row.enabled,
                    key: row.key_input.read(cx).value().to_string(),
                    value: row.value_input.read(cx).value().to_string(),
                })
                .collect();
            serde_json::to_string(&rows).expect("input rows serialize")
        };
        rustman_application::input_rows::parse_input_rows(&text)
    }

    fn toggle_mode(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.value(cx) {
            Ok(rows) => {
                if self.json_mode {
                    self.replace_rows(rows, window, cx);
                } else {
                    self.json.update(cx, |state, cx| {
                        state.set_value(
                            serde_json::to_string_pretty(&rows).expect("input rows serialize"),
                            window,
                            cx,
                        );
                    });
                }
                self.json_mode = !self.json_mode;
                self.error = None;
            }
            Err(error) => self.error = Some(error),
        }
        cx.notify();
    }
}

impl Render for InputRowsEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .size_full()
            .min_w_0()
            .min_h_0()
            .gap_2()
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("add-row")
                            .small()
                            .icon(IconName::Plus)
                            .label(tr("Add"))
                            .disabled(
                                self.json_mode
                                    || self.rows.len()
                                        >= rustman_application::input_rows::MAX_INPUT_ROWS,
                            )
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.push(
                                    InputRow {
                                        key: String::new(),
                                        value: String::new(),
                                        enabled: true,
                                    },
                                    window,
                                    cx,
                                );
                                this.rows
                                    .last()
                                    .unwrap()
                                    .1
                                    .key_input
                                    .update(cx, |state, cx| state.focus(window, cx));
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("row-editor-mode")
                            .small()
                            .ghost()
                            .label(if self.json_mode {
                                tr("Edit rows")
                            } else {
                                "Advanced JSON"
                            })
                            .on_click(
                                cx.listener(|this, _, window, cx| this.toggle_mode(window, cx)),
                            ),
                    ),
            )
            .when_some(self.error.clone(), |this, error| {
                this.child(div().text_sm().text_color(cx.theme().danger).child(error))
            })
            .child(if self.json_mode {
                Editor::new(&self.json)
                    .h_full()
                    .flex_1()
                    .min_h_0()
                    .into_any_element()
            } else {
                fill_scroll_viewport(
                    "input-rows-scroll",
                    v_flex()
                        .gap_2()
                        .w_full()
                        .when(self.rows.is_empty(), |this| {
                            this.child(
                                div()
                                    .py_6()
                                    .text_sm()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(tr("No entries. Add a row to get started.")),
                            )
                        })
                        .children(self.rows.iter().map(|(id, row)| {
                            let id = *id;
                            key_value_row(
                                ("input-row", id),
                                row,
                                false,
                                cx.listener(move |this, checked, _, cx| {
                                    if let Some((_, row)) =
                                        this.rows.iter_mut().find(|(row_id, _)| *row_id == id)
                                    {
                                        row.enabled = *checked;
                                        cx.notify();
                                    }
                                }),
                                cx.listener(move |this, _, _, cx| {
                                    this.rows.retain(|(row_id, _)| *row_id != id);
                                    cx.notify();
                                }),
                            )
                        })),
                )
                .into_any_element()
            })
    }
}
