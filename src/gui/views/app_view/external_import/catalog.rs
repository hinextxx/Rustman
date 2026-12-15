use super::*;
use gpui_kit::component::{input::Input, input::InputEvent, list::ListItem, text::TextView};
use rustman_application::import::{
    catalog::Catalog,
    openapi_catalog::{Inspection, MAX_SELECTED},
};
use std::{collections::BTreeSet, sync::Arc};

pub(super) struct Explorer {
    pub catalog: Arc<Catalog>,
    pub selected: BTreeSet<usize>,
    pub query: Entity<InputState>,
    pub inspection: Option<(usize, Inspection)>,
    _subscription: Subscription,
}

pub(super) fn render(
    state: &Entity<ImportState>,
    owner: &Entity<RustmanAppView>,
    layout: ui_layout::DialogLayout,
    cx: &App,
) -> AnyElement {
    let data = state.read(cx);
    let explorer = data.catalog.as_ref().expect("checked explorer");
    let query = explorer.query.read(cx).value().to_lowercase();
    let matching = explorer
        .catalog
        .entries()
        .iter()
        .enumerate()
        .filter(|(_, op)| {
            format!("{} {} {}", op.method, op.path, op.name)
                .to_lowercase()
                .contains(query.trim())
        })
        .map(|(index, _)| index)
        .collect::<Vec<_>>();
    let visible = matching.iter().take(100).copied().collect::<Vec<_>>();
    let mut content = layout.content().gap_2()
        .child(Label::new(format!("{} entries. {} {} selected (max 256). Showing {} of {} matches. Selection persists across filtering.", explorer.catalog.entries().len(), explorer.catalog.notice(), explorer.selected.len(), visible.len(), matching.len())).text_sm().whitespace_normal())
        .child(Input::new(&explorer.query).prefix(IconName::Search).w_full().disabled(data.busy));
    let select_state = state.clone();
    let select_owner = owner.clone();
    let shown = visible.clone();
    let clear_state = state.clone();
    let clear_owner = owner.clone();
    content = content.child(
        h_flex()
            .gap_2()
            .flex_wrap()
            .child(
                Button::new("import-entry-select-visible")
                    .small()
                    .label(tr("Select shown"))
                    .disabled(data.busy)
                    .on_click(move |_, _, cx| {
                        select_state.update(cx, |state, cx| {
                            if let Some(explorer) = &mut state.catalog {
                                let mut selected = explorer.selected.clone();
                                selected.extend(&shown);
                                if selected.len() > MAX_SELECTED {
                                    state.error = Some(
                                        "Selection exceeds 256 entries; nothing changed".into(),
                                    );
                                } else {
                                    explorer.selected = selected;
                                    state.error = None;
                                }
                            }
                            cx.notify();
                        });
                        select_owner.update(cx, |_, cx| cx.notify());
                    }),
            )
            .child(
                Button::new("import-entry-clear-selection")
                    .small()
                    .label(tr("Clear selection"))
                    .disabled(data.busy)
                    .on_click(move |_, _, cx| {
                        clear_state.update(cx, |state, cx| {
                            if let Some(explorer) = &mut state.catalog {
                                explorer.selected.clear();
                            }
                            cx.notify();
                        });
                        clear_owner.update(cx, |_, cx| cx.notify());
                    }),
            ),
    );
    let mut rows = layout.content().gap_1();
    if visible.is_empty() {
        rows =
            rows.child("No matching entries. Refine the search; existing selections are retained.");
    }
    for index in visible {
        let operation = &explorer.catalog.entries()[index];
        let text = format!(
            "{} {} / {}",
            operation.method.to_uppercase(),
            operation.path,
            operation.name
        );
        let label = if text.chars().count() > 160 {
            format!("{}...", text.chars().take(160).collect::<String>())
        } else {
            text
        };
        let choice = state.clone();
        let choice_owner = owner.clone();
        let inspect_state = state.clone();
        let inspect_owner = owner.clone();
        rows = rows.child(
            ListItem::new(("import-entry-operation", index)).child(
                h_flex()
                    .gap_2()
                    .min_w_0()
                    .items_center()
                    .child(
                        Checkbox::new(("import-entry-select", index))
                            .accessibility_label(format!(
                                "Select {} {}",
                                operation.method, operation.path
                            ))
                            .checked(explorer.selected.contains(&index))
                            .disabled(data.busy)
                            .on_click(move |checked, _, cx| {
                                choice.update(cx, |state, cx| {
                                    if let Some(explorer) = &mut state.catalog {
                                        if !*checked {
                                            explorer.selected.remove(&index);
                                        } else if explorer.selected.len() < MAX_SELECTED {
                                            explorer.selected.insert(index);
                                        } else {
                                            state.error = Some("Select at most 256 entries".into());
                                        }
                                    }
                                    cx.notify();
                                });
                                choice_owner.update(cx, |_, cx| cx.notify());
                            }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Label::new(label).text_sm().whitespace_normal()),
                    )
                    .child(
                        Button::new(("import-entry-inspect", index))
                            .accessibility_label(format!(
                                "Inspect {} {}",
                                operation.method, operation.path
                            ))
                            .small()
                            .label(tr("Inspect"))
                            .disabled(data.busy)
                            .on_click(move |_, _, cx| {
                                inspect_owner.update(cx, |this, cx| {
                                    this.inspect_import_entry(&inspect_state, index, cx)
                                })
                            }),
                    ),
            ),
        );
    }
    content = content.child(layout.scrolling_form(px(190.)).child(rows));
    if let Some((index, inspection)) = &explorer.inspection {
        content = content.child(Label::new(format!("Inspecting entry {}. Saved request definition, not wire data; includes sensitive source values. Review before importing.", index + 1)).text_sm().whitespace_normal());
        for diagnostic in &inspection.diagnostics {
            content = content.child(
                Label::new(format!("{}: {}", diagnostic.path, diagnostic.message))
                    .text_xs()
                    .whitespace_normal(),
            );
        }
        if let Some(template) = &inspection.template {
            if inspection.preview_limited {
                content = content
                    .child("Preview limited to 8 KiB; import uses the complete retained template.");
            }
            content = content.child(
                layout.pane(px(180.)).child(
                    TextView::markdown(
                        "import-entry-template-preview",
                        markdown_code_block("json", template),
                    )
                    .selectable(true)
                    .scrollable(true),
                ),
            );
        } else {
            content =
                content.child("This entry cannot be imported by the current qualified adapter.");
        }
    }
    content.into_any_element()
}

impl RustmanAppView {
    pub(super) fn explore_import_catalog(
        &mut self,
        state: &Entity<ImportState>,
        cx: &mut Context<Self>,
    ) {
        let data = state.read(cx);
        if data.busy
            || data.reload_required
            || !matches!(data.format, Format::OpenApi | Format::Har)
        {
            return;
        }
        let source = Source {
            files: vec![(
                format!("{} source", data.format.label()),
                data.editor.read(cx).value().to_string(),
            )],
        };
        let operation = uuid::Uuid::new_v4();
        if self.send_external_import(
            state,
            Command::ExploreCatalog {
                format: data.format,
                operation,
                workspace: data.workspace.0,
                source: source.clone(),
            },
            cx,
        ) {
            state.update(cx, |s, cx| {
                s.source = source;
                s.operation = operation;
                s.busy = true;
                s.error = None;
                s.report = None;
                cx.notify();
            });
        }
    }

    fn inspect_import_entry(
        &mut self,
        state: &Entity<ImportState>,
        index: usize,
        cx: &mut Context<Self>,
    ) {
        let data = state.read(cx);
        if data.busy || data.reload_required {
            return;
        }
        let Some(explorer) = &data.catalog else {
            return;
        };
        let operation = uuid::Uuid::new_v4();
        let command = Command::InspectEntry {
            operation,
            workspace: data.workspace.0,
            catalog: explorer.catalog.clone(),
            index,
        };
        if self.send_external_import(state, command, cx) {
            state.update(cx, |s, cx| {
                s.operation = operation;
                s.busy = true;
                s.error = None;
                cx.notify();
            });
        }
    }

    pub(super) fn apply_import_catalog(
        &mut self,
        state: &Entity<ImportState>,
        result: Result<Arc<Catalog>, String>,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(catalog) => {
                let query = cx.update_window(self.window_handle, |_, window, cx| {
                    cx.new(|cx| {
                        InputState::new(window, cx)
                            .localized_placeholder("Search method, path or summary", window, cx)
                            .validate(|s, _| s.len() <= 256)
                    })
                });
                if let Ok(query) = query {
                    let subscription = cx.subscribe(&query, |_, _, _: &InputEvent, cx| cx.notify());
                    state.update(cx, |state, cx| {
                        state.catalog = Some(Explorer {
                            catalog,
                            selected: BTreeSet::new(),
                            query,
                            inspection: None,
                            _subscription: subscription,
                        });
                        state.busy = false;
                        cx.notify();
                    });
                } else {
                    state.update(cx, |state, cx| {
                        state.busy = false;
                        state.error =
                            Some("Import window is unavailable; close and reopen Import".into());
                        cx.notify();
                    });
                }
            }
            Err(error) => state.update(cx, |s, cx| {
                s.busy = false;
                s.error = Some(error);
                cx.notify();
            }),
        }
    }
}
