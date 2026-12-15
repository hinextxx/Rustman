//! Editable Kit table over the same binding DTO used by capture and imports.
use super::*;
use rustman_application::domain::scenario::{validate_bindings, BindingSource, StepBinding};

struct Row {
    name: Entity<InputState>,
    kind: Entity<SelectState<Vec<&'static str>>>,
    value: Entity<InputState>,
    _subscriptions: Vec<Subscription>,
}
struct BindingTable {
    owner: WeakEntity<BindingsEditor>,
    rows: Vec<Row>,
}
impl TableDelegate for BindingTable {
    fn columns_count(&self, _: &App) -> usize {
        4
    }
    fn rows_count(&self, _: &App) -> usize {
        self.rows.len()
    }
    fn column(&self, index: usize, _: &App) -> Column {
        let (id, label, width) = [
            ("name", "Name", 155.),
            ("source", "Source", 130.),
            ("value", "Value / variable name", 240.),
            ("remove", "", 44.),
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
        let entry = &self.rows[row];
        match col {
            0 => Input::new(&entry.name).small().w_full().into_any_element(),
            1 => Select::new(&entry.kind).small().w_full().into_any_element(),
            2 => Input::new(&entry.value).small().w_full().into_any_element(),
            _ => {
                let owner = self.owner.clone();
                Button::new(("binding-remove", row))
                    .small()
                    .ghost()
                    .icon(IconName::Delete)
                    .accessibility_label(tr("Remove binding"))
                    .tooltip(tr("Remove binding"))
                    .on_click(move |_, _, cx| {
                        let _ = owner.update(cx, |this, cx| {
                            this.table.update(cx, |table, cx| {
                                table.delegate_mut().rows.remove(row);
                                cx.notify();
                            });
                            cx.notify();
                        });
                    })
                    .into_any_element()
            }
        }
    }
}

pub(super) struct BindingsEditor {
    table: Entity<TableState<BindingTable>>,
    json: Entity<EditorState>,
    advanced: bool,
    error: Option<String>,
    _subscriptions: Vec<Subscription>,
}
impl BindingsEditor {
    pub(super) fn new(values: &[StepBinding], window: &mut Window, cx: &mut Context<Self>) -> Self {
        let owner = cx.weak_entity();
        let table = cx.new(|cx| {
            TableState::new(
                BindingTable {
                    owner,
                    rows: vec![],
                },
                window,
                cx,
            )
        });
        let json = cx.new(|cx| EditorState::new(window, cx).language("json"));
        let subscriptions = vec![
            cx.observe(&table, |_, _, cx| cx.notify()),
            cx.subscribe(&json, |_, _, _: &InputEvent, cx| cx.notify()),
        ];
        let mut this = Self {
            table,
            json,
            advanced: false,
            error: None,
            _subscriptions: subscriptions,
        };
        for value in values {
            this.add(value, window, cx);
        }
        this
    }
    fn add(&mut self, binding: &StepBinding, window: &mut Window, cx: &mut Context<Self>) {
        let (index, value) = match &binding.source {
            BindingSource::Literal(value) => (0, value),
            BindingSource::Variable(value) => (1, value),
        };
        let name = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(binding.name.clone())
                .placeholder("NAME")
        });
        let kind = cx.new(|cx| {
            SelectState::new(
                vec!["Literal", "Variable"],
                Some(IndexPath::new(index)),
                window,
                cx,
            )
        });
        let value = cx.new(|cx| InputState::new(window, cx).default_value(value.clone()));
        let subscriptions = vec![
            cx.subscribe(&name, |_, _, _: &InputEvent, cx| cx.notify()),
            cx.subscribe(&value, |_, _, _: &InputEvent, cx| cx.notify()),
            cx.subscribe(&kind, |_, _, _: &SelectEvent<Vec<&'static str>>, cx| {
                cx.notify()
            }),
        ];
        self.table.update(cx, |table, cx| {
            table.delegate_mut().rows.push(Row {
                name,
                kind,
                value,
                _subscriptions: subscriptions,
            });
            cx.notify();
        });
    }
    pub(super) fn current(&self, cx: &App) -> Result<Vec<StepBinding>, String> {
        let values: Vec<StepBinding> = if self.advanced {
            let text = self.json.read(cx).value();
            if text.len() > 256 * 1024 {
                return Err("Binding JSON exceeds 256 KiB".into());
            }
            serde_json::from_str(&text)
                .map_err(|_| "Bindings must be an array of name/source entries")?
        } else {
            self.table
                .read(cx)
                .delegate()
                .rows
                .iter()
                .map(|row| {
                    let value = row.value.read(cx).value().to_string();
                    StepBinding {
                        name: row.name.read(cx).value().to_string(),
                        source: if row.kind.read(cx).selected_value() == Some(&"Variable") {
                            BindingSource::Variable(value)
                        } else {
                            BindingSource::Literal(value)
                        },
                    }
                })
                .collect()
        };
        validate_bindings(&values)?;
        Ok(values)
    }
    fn switch(&mut self, advanced: bool, window: &mut Window, cx: &mut Context<Self>) {
        match self.current(cx) {
            Ok(values) => {
                if advanced {
                    self.json.update(cx, |s, cx| {
                        s.set_value(serde_json::to_string_pretty(&values).unwrap(), window, cx)
                    });
                } else {
                    self.table.update(cx, |s, cx| {
                        s.delegate_mut().rows.clear();
                        cx.notify();
                    });
                    for value in &values {
                        self.add(value, window, cx);
                    }
                }
                self.error = None;
                self.advanced = advanced;
            }
            Err(error) => self.error = Some(error),
        }
        cx.notify();
    }
}
impl Render for BindingsEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .size_full()
            .min_h_0()
            .gap_1()
            .child(
                h_flex()
                    .items_center()
                    .gap_2()
                    .child(Label::new(tr("Bindings")).text_sm().flex_1())
                    .child(
                        Button::new("binding-mode")
                            .small()
                            .label(if self.advanced {
                                "Table"
                            } else {
                                "Advanced JSON"
                            })
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.switch(!this.advanced, window, cx)
                            })),
                    )
                    .child(
                        Button::new("binding-add")
                            .small()
                            .label(tr("Add"))
                            .icon(IconName::Plus)
                            .disabled(
                                self.advanced || self.table.read(cx).delegate().rows.len() >= 128,
                            )
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.add(
                                    &StepBinding {
                                        name: String::new(),
                                        source: BindingSource::Literal(String::new()),
                                    },
                                    window,
                                    cx,
                                )
                            })),
                    ),
            )
            .child(
                Label::new("Saved in this profile. Use variable references, not literal secrets.")
                    .text_xs(),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .when(self.advanced, |v| {
                        v.child(Editor::new(&self.json).size_full())
                    })
                    .when(!self.advanced, |v| v.child(DataTable::new(&self.table))),
            )
            .when_some(self.current(cx).err().or(self.error.clone()), |v, e| {
                v.child(
                    Label::new(e)
                        .text_xs()
                        .text_color(cx.theme().danger)
                        .whitespace_normal(),
                )
            })
    }
}
