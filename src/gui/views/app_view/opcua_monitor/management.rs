use super::*;

impl OpcUaMonitorView {
    pub(super) fn current(&self) -> Option<&MonitorDraft> {
        self.selected.and_then(|i| self.drafts.get(i))
    }

    pub(super) fn create_group(&mut self, copy: bool, window: &mut Window, cx: &mut Context<Self>) {
        let result = (|| {
            self.exchange_scope(cx)?;
            self.capture(cx)?;
            let action = if copy {
                MonitorEdit::Duplicate(
                    self.current()
                        .ok_or("No group selected")?
                        .config
                        .name
                        .clone(),
                )
            } else {
                MonitorEdit::New
            };
            monitor_management::apply(&self.drafts, &action)
        })();
        match result {
            Ok(groups) => {
                self.drafts = groups;
                self.load_group(self.drafts.len() - 1, window, cx);
                self.message = "Group created inactive. Save explicitly to persist.".into();
                self.refresh(cx);
            }
            Err(e) => self.failure(&e, cx),
        }
    }

    pub(crate) fn replace_managed_groups(
        &mut self,
        groups: Vec<MonitorDraft>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.block_cell_action(cx) {
            return;
        }
        let name = self.current().map(|d| d.config.name.clone());
        let selected = normalized_selection(&groups, name.as_deref());
        self.scope_revision = self.scope_revision.wrapping_add(1);
        self.drafts = groups;
        self.selected = selected;
        self.selected_nodes.clear();
        self.trend.clear();
        self.browsing = false;
        if let Some(index) = selected {
            self.load_group(index, window, cx);
        }
        self.message =
            "Local definitions removed. Save explicitly to persist; no device data was deleted."
                .into();
        self.refresh(cx);
    }

    pub(super) fn request_removal(&mut self, nodes: BTreeSet<String>, cx: &mut Context<Self>) {
        if self.block_cell_action(cx) || self.exchange_blocked() {
            return;
        }
        if let Some(draft) = self.current() {
            cx.emit(MonitorEvent::Delete(MonitorEdit::RemoveNodes {
                group: draft.config.name.clone(),
                nodes,
            }));
        }
    }

    pub(super) fn management_toolbar(&self, cx: &Context<Self>) -> impl IntoElement {
        let blocked = self.exchange_blocked();
        let full = self.drafts.len() >= rustman_iot_api::MAX_MONITOR_GROUPS;
        h_flex()
            .gap_1()
            .flex_wrap()
            .child(
                Button::new("monitor-new-group")
                    .small()
                    .icon(IconName::Plus)
                    .label(tr("New group"))
                    .tooltip(tr("Create an inactive group (maximum four)"))
                    .disabled(blocked || full)
                    .on_click(
                        cx.listener(|this, _, window, cx| this.create_group(false, window, cx)),
                    ),
            )
            .child(
                Button::new("monitor-copy-group")
                    .small()
                    .label(tr("Duplicate group"))
                    .tooltip(tr("Copy definitions only; the new group stays inactive"))
                    .disabled(blocked || full || self.selected.is_none())
                    .on_click(
                        cx.listener(|this, _, window, cx| this.create_group(true, window, cx)),
                    ),
            )
            .child(
                Button::new("monitor-delete-group")
                    .small()
                    .label(tr("Delete group"))
                    .tooltip(
                        "Remove local definitions after confirmation; does not delete server nodes",
                    )
                    .disabled(blocked || self.selected.is_none())
                    .on_click(cx.listener(|this, _, _, cx| {
                        if !this.exchange_blocked() {
                            if let Some(draft) = this.current() {
                                cx.emit(MonitorEvent::Delete(MonitorEdit::Delete(
                                    draft.config.name.clone(),
                                )));
                            }
                        }
                    })),
            )
    }

    pub(super) fn selection_toolbar(&self, cx: &Context<Self>) -> impl IntoElement {
        let visible: BTreeSet<_> = self
            .table
            .read(cx)
            .delegate()
            .rows
            .iter()
            .map(|r| r.node.clone())
            .collect();
        let hidden = self.selected_nodes.difference(&visible).count();
        let all = !visible.is_empty() && visible.is_subset(&self.selected_nodes);
        h_flex()
            .gap_2()
            .items_center()
            .flex_wrap()
            .child(
                Input::new(&self.search)
                    .prefix(IconName::Search)
                    .cleanable(true)
                    .disabled(self.has_cell_edit())
                    .w(px(220.)),
            )
            .child(
                Checkbox::new("monitor-select-visible")
                    .label(tr("Select visible"))
                    .checked(all)
                    .disabled(self.has_cell_edit() || visible.is_empty())
                    .on_click(cx.listener(move |this, checked, _, cx| {
                        if this.block_cell_action(cx) {
                            return;
                        }
                        for node in &visible {
                            if *checked {
                                this.selected_nodes.insert(node.clone());
                            } else {
                                this.selected_nodes.remove(node);
                            }
                        }
                        this.refresh(cx);
                    })),
            )
            .child(format!(
                "{} selected ({hidden} hidden)",
                self.selected_nodes.len()
            ))
            .child(
                Button::new("monitor-remove-selected")
                    .small()
                    .label(tr("Remove selected"))
                    .disabled(self.exchange_blocked() || self.selected_nodes.is_empty())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.request_removal(this.selected_nodes.clone(), cx)
                    })),
            )
    }
}

fn normalized_selection(groups: &[MonitorDraft], name: Option<&str>) -> Option<usize> {
    name.and_then(|name| groups.iter().position(|d| d.config.name == name))
        .or_else(|| (!groups.is_empty()).then_some(0))
}
