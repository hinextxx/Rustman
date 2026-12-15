use super::*;
use gpui_kit::component::label::Label;

impl Render for OpcUaMonitorView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let editing = self.has_cell_edit();
        let blocked = self.busy || self.recovering() || editing;
        let connected = self.connected && !blocked;
        let Some(selected) = self.selected else {
            return v_flex()
                .size_full()
                .min_h_0()
                .gap_2()
                .p_2()
                .child(self.management_toolbar(cx))
                .child(self.exchange_toolbar(cx))
                .child(
                    v_flex()
                        .flex_1()
                        .items_center()
                        .justify_center()
                        .gap_2()
                        .child(Icon::new(IconName::FolderOpen))
                        .child(tr("No monitoring groups"))
                        .child("Create a group or import node definitions. Groups start inactive."),
                )
                .child(self.message.clone())
                .into_any_element();
        };
        let active = self.active.contains(&self.drafts[selected].config.name);
        let weak = cx.entity().downgrade();
        let groups = self
            .drafts
            .iter()
            .enumerate()
            .map(|(i, d)| {
                Button::new(("monitor-group", i))
                    .small()
                    .label(d.config.name.clone())
                    .selected(Some(i) == self.selected)
                    .disabled(editing || self.busy && !self.recovering())
                    .on_click({
                        let weak = weak.clone();
                        move |_, window, cx| {
                            let _ = weak.update(cx, |this, cx| this.select(i, window, cx));
                        }
                    })
            })
            .collect::<Vec<_>>();
        v_flex()
            .size_full()
            .min_h_0()
            .min_w_0()
            .text_xs()
            .gap_2()
            .p_2()
            .child(h_flex().gap_2().flex_wrap().children(groups))
            .child(Label::new(self.selected_group_scope()).text_xs().whitespace_normal()
                .text_color(cx.theme().muted_foreground))
            .child(
                h_flex()
                    .gap_2()
                    .flex_wrap()
                    .child(self.management_toolbar(cx))
                    .child(self.exchange_toolbar(cx)),
            )
            .child(
                gpui_kit::component::collapsible::Collapsible::new()
                    .open(self.settings_open)
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .flex_wrap()
                            .child(
                                Checkbox::new("monitor-auto-recovery")
                                    .label(tr("Recover read-only monitoring"))
                                    .checked(self.recovery.enabled)
                                    .disabled(editing || self.recovery_cancel_requested)
                                    .on_click(cx.listener(|this, enabled, _, cx| {
                                        this.request_recovery(*enabled, cx)
                                    })),
                            )
                            .when(self.recovering(), |row| {
                                row.child(
                                    Button::new("monitor-cancel-recovery")
                                        .small()
                                        .label(if self.recovery_cancel_requested {
                                            tr("Stopping...")
                                        } else {
                                            "Cancel recovery"
                                        })
                                        .disabled(editing || self.recovery_cancel_requested)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.request_recovery(false, cx)
                                        })),
                                )
                            })
                            .child(
                                Button::new("monitor-settings")
                                    .small()
                                    .ghost()
                                    .icon(if self.settings_open {
                                        IconName::ChevronDown
                                    } else {
                                        IconName::ChevronRight
                                    })
                                    .label(tr("Group settings"))
                                    .disabled(editing)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if this.block_cell_action(cx) {
                                            return;
                                        }
                                        this.settings_open = !this.settings_open;
                                        cx.notify();
                                    })),
                            ),
                    )
                    .content(
                        h_flex()
                            .gap_2()
                            .items_end()
                            .flex_wrap()
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w(px(120.))
                                    .child(tr("Group"))
                                    .child(Input::new(&self.name).disabled(active || blocked)),
                            )
                            .child(
                                v_flex().w(px(110.)).child(tr("Publish (ms)")).child(
                                    Input::new(&self.publishing).disabled(active || blocked),
                                ),
                            )
                            .child(
                                v_flex().w(px(110.)).child(tr("Sample (ms)")).child(
                                    Input::new(&self.sampling).disabled(active || blocked),
                                ),
                            )
                            .child(
                                v_flex()
                                    .w(px(85.))
                                    .child(tr("Queue"))
                                    .child(Input::new(&self.queue).disabled(active || blocked)),
                            )
                            .child(
                                v_flex().w(px(115.)).child(tr("Deadband (abs.)")).child(
                                    Input::new(&self.deadband).disabled(active || blocked),
                                ),
                            )
                            .child(
                                Checkbox::new("monitor-discard-oldest")
                                    .label(tr("Discard oldest"))
                                    .checked(self.drafts[selected].config.discard_oldest)
                                    .disabled(active || blocked)
                                    .on_click(cx.listener(|this, checked, _, cx| {
                                        if this.block_cell_action(cx) {
                                            return;
                                        }
                                        if let Some(selected) = this.selected {
                                            this.drafts[selected].config.discard_oldest = *checked;
                                        }
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("monitor-save")
                                    .with_size(FORM_CONTROL_SIZE)
                                    .label(tr("Save"))
                                    .disabled(blocked)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if let Err(e) = this.capture(cx) {
                                            this.failure(&e, cx);
                                        } else {
                                            cx.emit(MonitorEvent::Save);
                                            this.message =
                                                "Monitoring definitions queued for workspace save"
                                                    .into();
                                            cx.notify();
                                        }
                                    })),
                            ),
                    ),
            )
            .when(
                self.recovery.enabled || !self.recovery_message.is_empty(),
                |view| {
                    view.child(
                        Label::new(format!(
                            "{} {}",
                            recovery_label(&self.recovery),
                            self.recovery_message
                        ))
                        .text_xs()
                        .whitespace_normal()
                        .text_color(cx.theme().muted_foreground),
                    )
                },
            )
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .flex_wrap()
                    .child(
                        Input::new(&self.node)
                            .w_full()
                            .flex_1()
                            .min_w(px(160.))
                            .disabled(blocked),
                    )
                    .child(
                        Button::new("monitor-add")
                            .small()
                            .label(tr("Add node"))
                            .disabled(blocked)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.add_nodes(vec![this.node.read(cx).value().to_string()], cx)
                            })),
                    )
                    .child(
                        Button::new("monitor-browse")
                            .small()
                            .label(tr("Browse"))
                            .disabled(!connected)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.browse(this.node.read(cx).value().to_string(), cx)
                            })),
                    )
                    .child(
                        Button::new("monitor-read")
                            .small()
                            .label(tr("Read once"))
                            .disabled(!connected)
                            .on_click(
                                cx.listener(|this, _, _, cx| this.execute(OperationKind::Read, cx)),
                            ),
                    )
                    .child(
                        Button::new("monitor-start")
                            .small()
                            .primary()
                            .label(if active { tr("Apply / retry") } else { tr("Subscribe") })
                            .disabled(!connected)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.execute(OperationKind::Subscribe, cx)
                            })),
                    )
                    .child(
                        Button::new("monitor-stop")
                            .small()
                            .label(tr("Stop"))
                            .disabled(
                                editing || !(connected && active
                                    || self.recovering()
                                        && self
                                            .recovery
                                            .groups
                                            .contains(&self.drafts[selected].config.name)),
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.execute(OperationKind::Unsubscribe, cx)
                            })),
                    ),
            )
            .when(self.browsing, |view| {
                view.child(
                    h_flex()
                        .gap_2()
                        .child(
                            Button::new("monitor-add-selected")
                                .small()
                                .label(tr("Add selected variables"))
                                .disabled(blocked || self.browser_selection.is_empty())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.add_nodes(
                                        this.browser_selection.iter().cloned().collect(),
                                        cx,
                                    )
                                })),
                        )
                        .child(
                            Button::new("monitor-load-more")
                                .small()
                                .label(tr("Load more"))
                                .disabled(blocked || !self.browse_more)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if this.block_cell_action(cx) {
                                        return;
                                    }
                                    this.browse_append = true;
                                    this.busy = true;
                                    cx.emit(MonitorEvent::Execute(OperationRequest {
                                        operation: OperationKind::Discover,
                                        target: this.browse_target.clone(),
                                        quantity: None,
                                        value: None,
                                        options: BTreeMap::from([(
                                            "continue".into(),
                                            DataValue::Boolean(true),
                                        )]),
                                    }));
                                    this.refresh(cx);
                                })),
                        )
                        .child(
                            Button::new("monitor-back")
                                .small()
                                .label(tr("Back to points"))
                                .disabled(blocked)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if this.block_cell_action(cx) {
                                        return;
                                    }
                                    this.browsing = false;
                                    this.refresh(cx);
                                })),
                        ),
                )
            })
            .when(!self.browsing, |v| v.child(self.selection_toolbar(cx)))
            .child(
                h_flex()
                    .gap_1()
                    .min_w_0()
                    .child(
                        div()
                            .id("monitor-status")
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .tooltip({
                                let message = self.message.clone();
                                move |window, cx| {
                                    gpui_kit::component::tooltip::Tooltip::new(message.clone())
                                        .build(window, cx)
                                }
                            })
                            .text_color(cx.theme().muted_foreground)
                            .child(Label::new(self.message.clone())),
                    )
                    .child(
                        Button::new("monitor-value-columns")
                            .xsmall()
                            .ghost()
                            .icon(IconName::ChevronLeft)
                            .label(tr("Values"))
                            .tooltip("Show point names and values. Click a NodeId to edit an inactive group; Enter applies, Escape cancels, Save persists. Right-click for row actions.")
                            .disabled(editing)
                            .on_click(cx.listener(|this, _, _, cx| {
                                if this.block_cell_action(cx) {
                                    return;
                                }
                                this.table
                                    .update(cx, |table, cx| table.scroll_to_col(0, cx));
                            })),
                    )
                    .child(
                        Button::new("monitor-metadata-columns")
                            .xsmall()
                            .ghost()
                            .label(tr("Metadata"))
                            .icon(IconName::ChevronRight)
                            .tooltip(tr("Show revised parameters, value types and receive timestamps"))
                            .disabled(editing)
                            .on_click(cx.listener(|this, _, _, cx| {
                                if this.block_cell_action(cx) {
                                    return;
                                }
                                this.table
                                    .update(cx, |table, cx| table.scroll_to_col(8, cx));
                            })),
                    ),
            )
            .when(self.trend.visible() && !self.settings_open, |panel| {
                panel.child(self.trend.render(
                    window,
                    cx,
                    cx.listener(|this, _, _, cx| {
                        this.trend.clear();
                        cx.notify();
                    }),
                ))
            })
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .child(DataTable::new(&self.table)),
            )
            .into_any_element()
    }
}

fn recovery_label(status: &rustman_iot_application::MonitorRecoveryStatus) -> String {
    use rustman_iot_application::MonitorRecoveryPhase;
    match status.phase {
        MonitorRecoveryPhase::Waiting { delay_ms } => {
            format!("Retry {}/5 in {} ms.", status.attempts + 1, delay_ms)
        }
        MonitorRecoveryPhase::Restoring => format!("Restoring ({}/5).", status.attempts),
        MonitorRecoveryPhase::Exhausted => "Retry budget exhausted; reconnect explicitly.".into(),
        MonitorRecoveryPhase::Stopped => "Recovery stopped.".into(),
        MonitorRecoveryPhase::Recovered => "Recovered with a data gap.".into(),
        MonitorRecoveryPhase::Idle => "Session only; restart stays disconnected.".into(),
    }
}
