use super::*;

pub(super) struct MonitorRow {
    pub(super) node: String,
    pub(super) title: String,
    pub(super) checked: bool,
    pub(super) selected: bool,
    pub(super) value: String,
    pub(super) status: String,
    pub(super) timestamp: String,
    pub(super) parameters: String,
    pub(super) data_type: String,
    pub(super) received: String,
    pub(super) selectable: bool,
    pub(super) navigable: bool,
    pub(super) browser: bool,
}
pub(super) struct MonitorTable {
    pub(super) owner: WeakEntity<OpcUaMonitorView>,
    pub(super) rows: Vec<MonitorRow>,
    pub(super) busy: bool,
    pub(super) editable: bool,
    pub(super) editing: Option<(String, Entity<super::super::point_cell::PointCellEditor>)>,
}
impl TableDelegate for MonitorTable {
    fn columns_count(&self, _: &App) -> usize {
        10
    }
    fn rows_count(&self, _: &App) -> usize {
        self.rows.len()
    }
    fn column(&self, i: usize, _: &App) -> Column {
        let i = display_column(i);
        let (key, label, width) = [
            ("enabled", "On", 48.),
            ("node", "NodeId / Name", 285.),
            ("value", "Value / Class", 140.),
            ("status", "Status", 180.),
            ("time", "Source timestamp", 190.),
            ("settings", "Actual sampling / queue", 185.),
            ("action", "", 80.),
            ("type", "Value type", 120.),
            ("received", "Received (Unix ms)", 180.),
            ("selection", "Select", 64.),
        ][i];
        Column::new(key, label)
            .width(px(width))
            .movable(false)
            .selectable(false)
    }
    fn context_menu(
        &mut self,
        row: usize,
        menu: gpui_kit::component::menu::PopupMenu,
        window: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> gpui_kit::component::menu::PopupMenu {
        use gpui_kit::component::menu::PopupMenuItem;
        let Some(data) = self.rows.get(row).filter(|data| !data.browser) else {
            return menu;
        };
        // Resolve focus before prepaint so the deferred menu has one a11y focus owner.
        window.focus(&menu.focus_handle(cx), cx);
        let node = data.node.clone();
        let owner = self.owner.clone();
        let inspect_owner = owner.clone();
        let inspect_node = node.clone();
        let identity = owner.upgrade().map(|v| {
            let view = v.read(cx);
            (view.scope_revision, view.generation)
        });
        let menu = menu.item(PopupMenuItem::new(tr("Inspect retained value...")).on_click(move |_, window, cx| {
            let _ = inspect_owner.update(cx, |this, cx| {
                if Some((this.scope_revision, this.generation)) != identity {
                    this.failure("Monitoring identity changed; reopen the row menu", cx);
                    return;
                }
                this.inspect_sample(&inspect_node, window, cx);
            });
        }));
        let scope = owner
            .upgrade()
            .and_then(|owner| owner.read(cx).exchange_scope(cx).ok());
        menu.item(
            PopupMenuItem::new(tr("Remove node definition..."))
                .disabled(self.busy || !data.navigable || scope.is_none())
                .on_click(move |_, _, cx| {
                    let _ = owner.update(cx, |this, cx| {
                        let Some(scope) = &scope else {
                            return;
                        };
                        if this.exchange_scope(cx).as_ref() != Ok(scope) {
                            this.message = "Monitoring scope changed; reopen the row menu.".into();
                            cx.notify();
                            return;
                        }
                        this.request_removal(BTreeSet::from([node.clone()]), cx);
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
        let col = display_column(col);
        let data = &self.rows[row];
        let node = data.node.clone();
        let browser = data.browser;
        let owner = self.owner.clone();
        if col == 1 && !browser {
            if let Some((original, editor)) = &self.editing {
                if original == &node {
                    return editor.clone().into_any_element();
                }
            }
            return Button::new(("monitor-node-cell", row))
                .xsmall()
                .ghost()
                .w_full()
                .label(node.clone())
                .tooltip(if self.editable {
                    inline::CELL_TOOLTIP
                } else {
                    "Finish the current cell and pending operations; stop this group to edit its NodeIds"
                })
                .disabled(!self.editable)
                .on_click(move |_, window, cx| {
                    let _ = owner.update(cx, |this, cx| this.edit_node_cell(node.clone(), window, cx));
                })
                .into_any_element();
        }
        if col == 2 && !browser {
            let value = data.value.clone();
            return h_flex()
                .min_w_0()
                .gap_1()
                .items_center()
                .child(div().flex_1().min_w_0().truncate().child(value))
                .child(
                    Button::new(("monitor-trend", row))
                        .xsmall()
                        .ghost()
                        .label(tr("Trend"))
                        .tooltip("Toggle this node in up to four independent trends; no extra subscriptions")
                        .disabled(self.editing.is_some())
                        .on_click(move |_, _, cx| {
                            let _ = owner.update(cx, |this, cx| {
                                if this.block_cell_action(cx) {
                                    return;
                                }
                                let Some(draft) = this.current() else {
                                    return;
                                };
                                let group = draft.config.name.clone();
                                let result = this.trend.toggle(
                                    super::super::industrial_trend::monitor_trend_key(
                                        &group, &node,
                                    ),
                                    node.clone(),
                                );
                                this.message = match result {
                                    Ok(true) => "Trend added; start monitoring separately".into(),
                                    Ok(false) => "Trend removed".into(), Err(error) => error.into(),
                                };
                                cx.notify();
                            });
                        }),
                )
                .into_any_element();
        }
        if col == 9 && !browser {
            return Checkbox::new(("monitor-selection", row))
                .checked(data.selected)
                .disabled(self.editing.is_some())
                .on_click(move |checked, _, cx| {
                    let _ = owner.update(cx, |this, cx| {
                        if this.block_cell_action(cx) {
                            return;
                        }
                        if *checked {
                            this.selected_nodes.insert(node.clone());
                        } else {
                            this.selected_nodes.remove(&node);
                        }
                        this.refresh(cx);
                    });
                })
                .into_any_element();
        }
        if col == 0 {
            return Checkbox::new(("monitor-point", row))
                .checked(data.checked)
                .disabled(self.busy || !data.selectable)
                .on_click(move |checked, _, cx| {
                    let _ = owner.update(cx, |this, cx| {
                        if this.block_cell_action(cx) {
                            return;
                        }
                        let Some(selected) = this.selected else {
                            return;
                        };
                        if browser {
                            if *checked {
                                this.browser_selection.insert(node.clone());
                            } else {
                                this.browser_selection.remove(&node);
                            }
                        } else {
                            this.trend.clear();
                            let draft = &mut this.drafts[selected];
                            if *checked {
                                draft.disabled.remove(&node);
                            } else {
                                draft.disabled.insert(node.clone());
                            }
                        }
                        let active = this.active.contains(&this.drafts[selected].config.name);
                        if !browser && active {
                            let draft = &this.drafts[selected];
                            let any_enabled = draft
                                .config
                                .nodes
                                .iter()
                                .any(|n| !draft.disabled.contains(n));
                            this.execute(
                                if any_enabled {
                                    OperationKind::Subscribe
                                } else {
                                    OperationKind::Unsubscribe
                                },
                                cx,
                            );
                        } else {
                            this.refresh(cx);
                        }
                    });
                })
                .into_any_element();
        }
        if col == 6 {
            return Button::new(("monitor-row-action", row))
                .xsmall()
                .label(if browser { tr("Open") } else { tr("Remove") })
                .disabled(self.busy || !data.navigable)
                .on_click(move |_, _, cx| {
                    let _ = owner.update(cx, |this, cx| {
                        if browser {
                            this.browse(node.clone(), cx);
                        } else {
                            this.request_removal(BTreeSet::from([node.clone()]), cx);
                        }
                    });
                })
                .into_any_element();
        }
        let value = match col {
            1 => {
                if browser {
                    format!("{} ({})", data.title, data.node)
                } else {
                    data.node.clone()
                }
            }
            2 => data.value.clone(),
            3 => data.status.clone(),
            4 => data.timestamp.clone(),
            5 => data.parameters.clone(),
            7 => data.data_type.clone(),
            8 => data.received.clone(),
            _ => String::new(),
        };
        div()
            .size_full()
            .flex()
            .items_center()
            .text_xs()
            .overflow_hidden()
            .child(value)
            .into_any_element()
    }
}

fn display_column(index: usize) -> usize {
    // Keep row navigation beside the value, before optional metadata columns.
    [9, 0, 1, 2, 6, 3, 4, 5, 7, 8][index]
}
