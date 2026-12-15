use super::super::point_cell::PointCellEditor;
use super::*;
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use rustman_iot_application::validate_dlt645_read_list;

pub(super) struct ReadListTable {
    pub owner: WeakEntity<Dlt645WorkspaceView>,
    pub rows: Vec<Dlt645Read>,
    pub busy: bool,
    pub editing: Option<(usize, usize, Entity<PointCellEditor>)>,
}
impl Dlt645WorkspaceView {
    pub(super) fn has_list_edit(&self, cx: &App) -> bool {
        self.list_table.read(cx).delegate().editing.is_some()
    }
    fn refresh_list(&mut self, cx: &mut Context<Self>) {
        self.list_table.update(cx, |table, cx| {
            table.delegate_mut().rows = self.draft.read_list.clone();
            table.refresh(cx);
        });
        cx.notify();
    }
    pub(super) fn add_target(&mut self, cx: &mut Context<Self>) {
        if self.activity.pending() || self.activity.polling || self.has_list_edit(cx) {
            return;
        }
        let result = self
            .draft(cx)
            .and_then(|draft| draft.read())
            .and_then(|target| {
                let mut targets = self.draft.read_list.clone();
                targets.push(target);
                validate_dlt645_read_list(&targets)?;
                self.draft.read_list = targets;
                Ok(())
            });
        self.message = result.map_or_else(
            |e| e,
            |()| "Target added to draft list; Save persists it. Nothing sent.".into(),
        );
        self.tab = 1;
        self.refresh_list(cx);
    }
    pub(super) fn start_cycle(&mut self, cx: &mut Context<Self>) {
        if !self.activity.connected || self.activity.pending() || self.has_list_edit(cx) {
            return;
        }
        match self.draft(cx).and_then(|draft| {
            self.draft = draft;
            Dlt645ReadCycle::new(self.draft.read_list.clone())
        }) {
            Ok(cycle) => {
                self.cycle = Some(cycle);
                self.next_target(cx);
            }
            Err(error) => {
                self.activity.polling = false;
                self.list_polling = false;
                self.message = error;
                cx.notify();
            }
        }
    }
    pub(super) fn next_target(&mut self, cx: &mut Context<Self>) {
        if let Some(target) = self.cycle.as_ref().and_then(|c| c.current()).cloned() {
            self.send(Command::Read(target.clone()), cx);
            if self.activity.pending() {
                self.message = format!(
                    "Reading {}:{:08X} sequentially; observations are not atomic",
                    target.meter, target.identifier
                );
            }
        } else {
            self.cycle = None;
            self.message = if self.activity.polling {
                "Read list completed; waiting for next explicit polling interval."
            } else {
                "Read list completed; retained observations are not atomic."
            }
            .into();
        }
        cx.notify();
    }
    fn edit_target(&mut self, row: usize, col: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.activity.pending() || self.activity.polling || self.has_list_edit(cx) {
            return;
        }
        let Some(original) = self.draft.read_list.get(row).cloned() else {
            return;
        };
        let value = if col == 0 {
            original.meter.clone()
        } else {
            format!("{:08X}", original.identifier)
        };
        let owner = cx.entity().downgrade();
        let cancel_owner = owner.clone();
        let editor = cx.new(|cx| {
            PointCellEditor::new(
                value,
                Vec::new(),
                "Apply draft target; Save persists. No read is sent.",
                move |value, window, cx| {
                    owner
                        .update(cx, |this, cx| {
                            if this.activity.pending()
                                || this.activity.polling
                                || this.draft.read_list.get(row) != Some(&original)
                            {
                                return Err("Target changed or list is active".into());
                            }
                            let mut targets = this.draft.read_list.clone();
                            if col == 0 {
                                targets[row].meter = value.trim().into();
                            } else {
                                let value = value.trim();
                                if value.len() != 8 || !value.bytes().all(|b| b.is_ascii_hexdigit())
                                {
                                    return Err("Identifier requires 8 hexadecimal digits".into());
                                }
                                targets[row].identifier =
                                    u32::from_str_radix(value, 16).map_err(|e| e.to_string())?;
                            }
                            validate_dlt645_read_list(&targets)?;
                            this.draft.read_list = targets;
                            this.list_table.update(cx, |table, cx| {
                                table.delegate_mut().editing = None;
                                cx.notify();
                            });
                            this.message =
                                "Target changed in draft; Save persists. Nothing sent.".into();
                            this.refresh_list(cx);
                            this.list_table.read(cx).focus_handle(cx).focus(window, cx);
                            Ok(())
                        })
                        .unwrap_or_else(|_| Err("Meter workspace closed".into()))
                },
                move |window, cx| {
                    let _ = cancel_owner.update(cx, |this, cx| {
                        this.list_table.update(cx, |table, cx| {
                            table.delegate_mut().editing = None;
                            cx.notify();
                        });
                        this.list_table.read(cx).focus_handle(cx).focus(window, cx);
                        cx.notify();
                    });
                },
                window,
                cx,
            )
        });
        self.list_table.update(cx, |table, cx| {
            table.delegate_mut().editing = Some((row, col, editor));
            cx.notify();
        });
        cx.notify();
    }
}
impl TableDelegate for ReadListTable {
    fn columns_count(&self, _: &App) -> usize {
        2
    }
    fn rows_count(&self, _: &App) -> usize {
        self.rows.len()
    }
    fn column(&self, col: usize, _: &App) -> Column {
        let (id, name) = if col == 0 {
            ("meter", "Meter address (12 digits)")
        } else {
            ("identifier", "Identifier (8 hex digits)")
        };
        Column::new(id, name)
            .width(px(300.))
            .movable(false)
            .selectable(false)
    }
    fn context_menu(
        &mut self,
        row: usize,
        menu: PopupMenu,
        window: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> PopupMenu {
        let Some(target) = self.rows.get(row).cloned() else {
            return menu;
        };
        // Focus before the deferred menu is prepainted, not midway through the a11y frame.
        window.focus(&menu.focus_handle(cx), cx);
        let owner = self.owner.clone();
        menu.item(
            PopupMenuItem::new(tr("Remove draft target"))
                .disabled(self.busy || self.editing.is_some())
                .on_click(move |_, _, cx| {
                    let _ = owner.update(cx, |this, cx| {
                        if this.activity.pending()
                            || this.activity.polling
                            || this.has_list_edit(cx)
                        {
                            return;
                        }
                        this.draft.read_list.retain(|row| row != &target);
                        this.message =
                            "Target removed from draft; Save persists. Nothing sent.".into();
                        this.refresh_list(cx);
                    });
                }),
        )
    }
    fn render_td(
        &mut self,
        row: usize,
        col: usize,
        _: &mut Window,
        _: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        if let Some((r, c, editor)) = &self.editing {
            if *r == row && *c == col {
                return editor.clone().into_any_element();
            }
        }
        let target = &self.rows[row];
        let owner = self.owner.clone();
        Button::new(("meter-list-cell", row * 2 + col))
            .ghost()
            .xsmall()
            .w_full()
            .label(if col == 0 {
                target.meter.clone()
            } else {
                format!("{:08X}", target.identifier)
            })
            .disabled(self.busy || self.editing.is_some())
            .tooltip(
                "Edit draft cell; Enter applies, Escape cancels. Right-click removes a target.",
            )
            .on_click(move |_, window, cx| {
                let _ = owner.update(cx, |this, cx| this.edit_target(row, col, window, cx));
            })
            .into_any_element()
    }
}
