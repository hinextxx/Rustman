//! Dialog-owned controls over an application-owned optimistic environment draft.
mod exchange;
use super::*;
use gpui_kit::component::{
    checkbox::Checkbox,
    input::{InputEvent, Textarea},
    label::Label,
    table::{Column, DataTable, TableDelegate},
    Disableable, StyledExt, WindowExt,
};
use rustman_application::{
    domain::{catalog::EnvironmentEntry, EnvironmentEntryId, EnvironmentId, WorkspaceId},
    environment::editor::EnvironmentDraft,
};

pub(super) struct EnvironmentEditor {
    focus: FocusHandle,
    owner: WeakEntity<RustmanAppView>,
    workspace: (WorkspaceId, std::path::PathBuf),
    operation: uuid::Uuid,
    draft: Option<EnvironmentDraft>,
    table: Entity<TableState<EnvironmentTable>>,
    editing: Option<(EnvironmentEntryId, bool, Entity<TextareaState>)>,
    busy: bool,
    message: Option<String>,
    confirm_close: bool,
}

struct EnvironmentTable {
    owner: WeakEntity<EnvironmentEditor>,
    rows: Vec<EnvironmentEntry>,
    editing: Option<(EnvironmentEntryId, bool, Entity<TextareaState>)>,
    busy: bool,
}

impl TableDelegate for EnvironmentTable {
    fn columns_count(&self, _: &App) -> usize {
        4
    }
    fn rows_count(&self, _: &App) -> usize {
        self.rows.len()
    }
    fn column(&self, index: usize, _: &App) -> Column {
        let (id, title, width) = [
            ("enabled", "Enabled", 75.),
            ("key", "Key", 240.),
            ("value", "Value", 420.),
            ("actions", "Order / Remove", 125.),
        ][index];
        Column::new(id, title)
            .width(px(width))
            .movable(false)
            .resizable(true)
            .selectable(false)
    }
    fn render_td(
        &mut self,
        row: usize,
        column: usize,
        _: &mut Window,
        _: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let data = &self.rows[row];
        let id = data.id;
        let owner = self.owner.clone();
        if column == 0 {
            return Checkbox::new(("environment-enabled", row))
                .checked(data.enabled)
                .disabled(self.busy)
                .on_click(move |enabled, _, cx| {
                    let _ = owner.update(cx, |this, cx| {
                        this.change(|draft| draft.edit(id, None, None, Some(*enabled)), cx);
                    });
                })
                .into_any_element();
        }
        if column == 1 || column == 2 {
            let key = column == 1;
            if let Some((editing, field, input)) = &self.editing {
                if *editing == id && *field == key {
                    let next = owner.clone();
                    let previous = owner.clone();
                    return div()
                        .w_full()
                        .key_context("RustmanEnvironmentCell")
                        .capture_action(
                            move |_: &crate::gui::actions::NextCellControl, window, cx| {
                                cx.stop_propagation();
                                let _ = next.update(cx, |state, cx| state.next_cell(1, window, cx));
                            },
                        )
                        .capture_action(
                            move |_: &crate::gui::actions::PreviousCellControl, window, cx| {
                                cx.stop_propagation();
                                let _ = previous
                                    .update(cx, |state, cx| state.next_cell(-1, window, cx));
                            },
                        )
                        .child(
                            Textarea::new(input)
                                .small()
                                .h(px(30.))
                                .w_full()
                                .disabled(self.busy)
                                .aria_label(if key {
                                    "Variable key"
                                } else {
                                    "Variable value"
                                }),
                        )
                        .into_any_element();
                }
            }
            let text = if key { &data.key } else { &data.value };
            let preview = text
                .chars()
                .take(160)
                .collect::<String>()
                .replace('\r', "\\r")
                .replace('\n', "\\n")
                .replace('\t', "\\t");
            return Button::new(("environment-cell", row * 2 + column))
                .small()
                .ghost()
                .w_full()
                .label(if preview.is_empty() {
                    "(empty)".to_string()
                } else {
                    preview
                })
                .accessibility_label(format!(
                    "Edit {} for {}",
                    if key { "key" } else { "value" },
                    data.key
                ))
                .disabled(self.busy)
                .on_click(move |_, window, cx| {
                    let _ = owner.update(cx, |this, cx| this.edit_cell(id, key, window, cx));
                })
                .into_any_element();
        }
        let down = owner.clone();
        let remove = owner.clone();
        h_flex()
            .gap_1()
            .items_center()
            .child(
                Button::new(("environment-up", row))
                    .xsmall()
                    .ghost()
                    .icon(IconName::ArrowUp)
                    .tooltip(tr("Move row up"))
                    .accessibility_label(tr("Move variable up"))
                    .disabled(self.busy || row == 0)
                    .on_click(move |_, _, cx| {
                        let _ = owner.update(cx, |this, cx| {
                            this.change(|draft| draft.move_row(id, -1), cx)
                        });
                    }),
            )
            .child(
                Button::new(("environment-down", row))
                    .xsmall()
                    .ghost()
                    .icon(IconName::ArrowDown)
                    .tooltip(tr("Move row down"))
                    .accessibility_label(tr("Move variable down"))
                    .disabled(self.busy || row + 1 == self.rows.len())
                    .on_click(move |_, _, cx| {
                        let _ = down.update(cx, |this, cx| {
                            this.change(|draft| draft.move_row(id, 1), cx)
                        });
                    }),
            )
            .child(
                Button::new(("environment-remove", row))
                    .xsmall()
                    .ghost()
                    .icon(IconName::Delete)
                    .tooltip(tr("Remove from draft"))
                    .accessibility_label(tr("Remove variable from draft"))
                    .disabled(self.busy)
                    .on_click(move |_, _, cx| {
                        let _ =
                            remove.update(cx, |this, cx| this.change(|draft| draft.remove(id), cx));
                    }),
            )
            .into_any_element()
    }
}

impl EnvironmentEditor {
    fn new(
        owner: WeakEntity<RustmanAppView>,
        workspace: (WorkspaceId, std::path::PathBuf),
        operation: uuid::Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let weak = cx.entity().downgrade();
        let table = cx.new(|cx| {
            TableState::new(
                EnvironmentTable {
                    owner: weak,
                    rows: Vec::new(),
                    editing: None,
                    busy: true,
                },
                window,
                cx,
            )
        });
        Self {
            focus: cx.focus_handle(),
            owner,
            workspace,
            operation,
            table,
            draft: None,
            editing: None,
            busy: true,
            message: None,
            confirm_close: false,
        }
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.table.update(cx, |table, cx| {
            table.delegate_mut().rows = self
                .draft
                .as_ref()
                .map(|draft| draft.environment().entries.clone())
                .unwrap_or_default();
            table.delegate_mut().editing = self.editing.clone();
            table.delegate_mut().busy = self.busy;
            cx.notify();
        });
        cx.notify();
    }

    fn change(
        &mut self,
        change: impl FnOnce(&mut EnvironmentDraft) -> Result<(), String>,
        cx: &mut Context<Self>,
    ) {
        if self.busy {
            return;
        }
        if let Some(draft) = &mut self.draft {
            self.message = change(draft).err();
            self.confirm_close = false;
            self.refresh(cx);
        }
    }

    fn edit_cell(
        &mut self,
        id: EnvironmentEntryId,
        key: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy {
            return;
        }
        let Some(row) = self
            .draft
            .as_ref()
            .and_then(|draft| draft.environment().entries.iter().find(|row| row.id == id))
        else {
            return;
        };
        let value = if key { &row.key } else { &row.value };
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, 1)
                .default_value(value.clone())
        });
        cx.subscribe(&input, move |this, input, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                let value = input.read(cx).value().to_string();
                this.change(
                    |draft| {
                        draft.edit(
                            id,
                            key.then(|| value.clone()),
                            (!key).then_some(value),
                            None,
                        )
                    },
                    cx,
                );
            }
        })
        .detach();
        self.editing = Some((id, key, input.clone()));
        self.refresh(cx);
        input.update(cx, |input, cx| {
            input.focus(window, cx);
            input.select_all(window, cx);
        });
    }

    fn next_cell(&mut self, offset: isize, window: &mut Window, cx: &mut Context<Self>) {
        let Some((id, key, _)) = &self.editing else {
            return;
        };
        let Some(draft) = &self.draft else {
            return;
        };
        let Some(row) = draft
            .environment()
            .entries
            .iter()
            .position(|row| row.id == *id)
        else {
            return;
        };
        let position = row * 2 + usize::from(!key);
        let next = position
            .checked_add_signed(offset)
            .filter(|next| *next < draft.environment().entries.len() * 2);
        if let Some(next) = next {
            let id = draft.environment().entries[next / 2].id;
            self.edit_cell(id, next % 2 == 0, window, cx);
        } else if offset < 0 {
            window.focus_prev(cx);
        } else {
            window.focus_next(cx);
        }
    }

    pub(super) fn request_close(&mut self, cx: &mut Context<Self>) -> bool {
        if self.busy {
            return false;
        }
        if self.draft.as_ref().is_some_and(EnvironmentDraft::is_dirty) {
            self.confirm_close = true;
            cx.notify();
            false
        } else {
            true
        }
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(draft) = self.draft.as_ref() else {
            return;
        };
        if let Err(message) = draft.validate() {
            self.message = Some(message);
            cx.notify();
            return;
        }
        let draft = draft.clone();
        let operation = uuid::Uuid::new_v4();
        let workspace = self.workspace.clone();
        let admitted = self
            .owner
            .update(cx, |owner, cx| {
                if owner.workspaces.frozen
                    || owner.workspaces.identity().as_ref() != Some(&workspace)
                    || owner.shutdown_pending
                {
                    return false;
                }
                owner.queue_gui_intent(
                    GuiIntent::SaveEnvironmentEditor {
                        operation,
                        draft: Box::new(draft),
                    },
                    cx,
                )
            })
            .unwrap_or(false);
        if admitted {
            self.operation = operation;
            self.busy = true;
            self.message = None;
            self.refresh(cx);
        } else {
            self.message = Some("Environment Save was not admitted; your draft is retained".into());
            cx.notify();
        }
    }
}

impl Render for EnvironmentEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dirty = self.draft.as_ref().is_some_and(EnvironmentDraft::is_dirty);
        let title = self
            .draft
            .as_ref()
            .map(|draft| {
                format!(
                    "{}{}",
                    draft.environment().name,
                    if dirty { " *" } else { "" }
                )
            })
            .unwrap_or_else(|| {
                if self.busy {
                    "Loading environment..."
                } else {
                    "Environment unavailable"
                }
                .into()
            });
        v_flex().id("environment-editor").track_focus(&self.focus).size_full().min_h_0().min_w_0().gap_2()
            .capture_any_mouse_down(cx.listener(|this, _, window, cx| {
                if !this.focus.contains_focused(window, cx) { this.focus.focus(window, cx); }
            }))
            .capture_action(cx.listener(|this, _: &crate::gui::actions::Save, _, cx| { cx.stop_propagation(); this.save(cx); }))
            .capture_action(cx.listener(|this, _: &crate::gui::actions::Send, _, cx| { cx.stop_propagation(); this.message = Some("Close the environment editor before sending a request".into()); cx.notify(); }))
            .child(h_flex().items_center().gap_2().flex_shrink_0()
                .child(Label::new(title).font_semibold())
                .child(div().flex_1())
                .child(self.exchange_actions(cx))
                .child(Button::new("environment-add").small().icon(IconName::Plus).label(tr("Add variable")).disabled(self.busy)
                    .on_click(cx.listener(|this, _, _, cx| { this.change(|draft| draft.add().map(|_| ()), cx); }))))
            .child(Label::new("Edit cells directly. Values are saved as plaintext. Save commits this environment only.").text_sm().whitespace_normal())
            .child(div().flex_1().min_h_0().min_w_0().overflow_hidden().child(DataTable::new(&self.table).bordered(true).stripe(false)))
            .when_some(self.message.clone(), |view, message| view.child(Label::new(message).text_color(cx.theme().danger).text_sm().whitespace_normal()))
            .when(self.confirm_close, |view| view.child(h_flex().gap_2().items_center().flex_shrink_0()
                .child(Label::new(tr("Discard unsaved environment changes?")).text_sm())
                .child(Button::new("environment-keep").small().label(tr("Keep editing")).on_click(cx.listener(|this, _, _, cx| { this.confirm_close = false; cx.notify(); })))
                .child(Button::new("environment-discard-close").small().danger().label(tr("Discard and close")).on_click(|_, window, cx| window.close_dialog(cx)))))
            .child(h_flex().gap_2().items_center().flex_shrink_0()
                .child(Label::new(if self.busy { "Waiting for storage..." } else if self.draft.is_none() { "Not loaded" } else if dirty { "Unsaved changes" } else { "Saved" }).text_sm())
                .child(div().flex_1())
                .child(Button::new("environment-discard").label(tr("Discard")).disabled(self.busy || !dirty).on_click(cx.listener(|this, _, _, cx| {
                    if let Some(draft) = &mut this.draft { draft.discard(); } this.editing = None; this.message = None; this.confirm_close = false; this.refresh(cx);
                })))
                .child(Button::new("environment-close").label(tr("Close")).disabled(self.busy).on_click(cx.listener(|this, _, window, cx| { if this.request_close(cx) { window.close_dialog(cx); } })))
                .child(Button::new("environment-save").primary().label(tr("Save environment")).disabled(self.busy || !dirty).on_click(cx.listener(|this, _, _, cx| this.save(cx)))))
    }
}

impl RustmanAppView {
    pub(super) fn open_environment_editor(
        &mut self,
        environment: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(workspace) = self.workspaces.identity() else {
            return;
        };
        let Ok(environment) = environment.parse::<EnvironmentId>() else {
            return;
        };
        if self.workspaces.frozen || self.shutdown_pending {
            return;
        }
        let operation = uuid::Uuid::new_v4();
        let owner = cx.entity().downgrade();
        let state =
            cx.new(|cx| EnvironmentEditor::new(owner, workspace.clone(), operation, window, cx));
        self.environment_editor = Some(state.downgrade());
        if !self.queue_gui_intent(
            GuiIntent::LoadEnvironmentEditor {
                operation,
                workspace: workspace.0,
                environment,
            },
            cx,
        ) {
            self.environment_editor = None;
            return;
        }
        let cancel = state.clone();
        let focus = state.read(cx).focus.clone();
        self.open_deferred_dialog_with_focus(Some(focus), cx, move |dialog, window, _| {
            let layout = ui_layout::DialogLayout::new(window.viewport_size(), px(1000.));
            layout
                .frame(dialog)
                .title(tr("Environment editor"))
                .overlay_closable(false)
                .close_button(false)
                .on_cancel({
                    let cancel = cancel.clone();
                    move |_, _, cx| cancel.update(cx, |state, cx| state.request_close(cx))
                })
                .child(layout.pane(px(420.)).child(state.clone()))
        });
    }

    pub(super) fn apply_environment_editor(
        &mut self,
        operation: uuid::Uuid,
        result: Result<EnvironmentDraft, String>,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = self
            .environment_editor
            .as_ref()
            .and_then(WeakEntity::upgrade)
        else {
            return;
        };
        if state.read(cx).operation != operation
            || self.workspaces.identity().as_ref() != Some(&state.read(cx).workspace)
        {
            return;
        }
        state.update(cx, |state, cx| {
            state.busy = false;
            state.editing = None;
            match result {
                Ok(draft) => {
                    state.draft = Some(draft);
                    state.message = None;
                }
                Err(message) => {
                    state.message = Some(format!(
                    "{message}. Your draft is retained; reopen the editor to reload saved data."
                ))
                }
            }
            state.refresh(cx);
        });
    }

    pub(super) fn environment_editor_blocks_shutdown(&self, cx: &mut Context<Self>) -> bool {
        let Some(state) = self
            .environment_editor
            .as_ref()
            .and_then(WeakEntity::upgrade)
        else {
            return false;
        };
        state.update(cx, |state, cx| !state.request_close(cx))
    }
}
