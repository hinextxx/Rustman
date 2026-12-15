use super::*;

impl PointListsView {
    fn input(&self, key: &str, label: &str, width: f32, cx: &App) -> AnyElement {
        if key == "type" {
            return v_flex()
                .w(px(width))
                .gap_1()
                .child(label.to_string())
                .child(
                    gpui_kit::component::select::Select::new(&self.data_type)
                        .small()
                        .disabled(self.running || self.writing || self.preview.is_some() || self.table.read(cx).delegate().editing.is_some()),
                )
                .into_any_element();
        }
        v_flex()
            .w(px(width))
            .gap_1()
            .child(label.to_string())
            .child(
                Input::new(&self.fields[key])
                    .small()
                    .disabled(self.running || self.writing || self.preview.is_some() || self.table.read(cx).delegate().editing.is_some()),
            )
            .into_any_element()
    }
}

impl Render for PointListsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let cell_pending = self.table.read(cx).delegate().editing.is_some();
        let busy = self.running || self.writing || cell_pending;
        let connected = self.connected.as_ref() == Some(&self.protocol);
        let indices: Vec<_> = self
            .drafts
            .iter()
            .enumerate()
            .filter(|(_, d)| d.protocol == self.protocol)
            .map(|(i, _)| i)
            .collect();
        if self.selected.is_none() && indices.is_empty() {
            return v_flex().size_full().min_w_0().min_h_0().p(PANEL_PADDING)
                .child(centered_content("client-point-lists-empty",
                    super::super::ui_layout::empty_state_content(cx, "No point lists yet",
                        "Create an empty list or import client definitions. Acquisition stays explicit.")
                        .child(h_flex().w_full().justify_center().gap_2()
                            .child(self.new_list_button("point-empty-new-list", cx).primary())
                            .child(self.import_button(cx)))))
                .child(div().text_xs().whitespace_normal().child(tr(&self.message).to_owned()));
        }
        let selected = indices
            .iter()
            .position(|i| Some(*i) == self.selected)
            .unwrap_or_default();
        let tabs = indices
            .iter()
            .map(|i| Tab::new().label(self.drafts[*i].name.clone()))
            .collect::<Vec<_>>();
        let modbus = rustman_iot_application::is_modbus(&self.protocol);
        v_flex()
            .size_full()
            .min_w_0()
            .min_h_0()
            .gap_2()
            .p_2()
            .text_xs()
            .child(
                h_flex()
                    .gap_2()
                    .min_w_0()
                    .child(
                        div().flex_1().min_w_0().child(
                            super::super::ui_layout::workspace_tabs("point-list-tabs")
                                .selected_index(selected)
                                .children(tabs)
                                .on_click(cx.listener(move |this, index: &usize, _, cx| {
                                    if let Some(i) = indices.get(*index) {
                                        if this.selected != Some(*i) {
                                            cx.emit(PointListEvent::Navigate(PointNavigation::List(this.drafts[*i].id.clone())));
                                        }
                                    }
                                })),
                        ),
                    )
                    .child(self.new_list_button("point-new-list", cx))
                    .child(
                        Button::new("point-list-remove")
                            .small()
                            .icon(IconName::Close)
                            .tooltip(tr("Remove this local list definition; Save to persist"))
                            .disabled(busy || self.editor || self.preview.is_some() || self.selected.is_none())
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(PointListEvent::Delete(PointEdit::DeleteList)))),
                    ),
            )
            .child(
                h_flex()
                    .gap_2()
                    .items_end()
                    .flex_wrap()
                    .child(self.exchange_buttons(cx))
                    .when(modbus, |row| row.child(Checkbox::new("typed-point-write").label(tr("Typed writes"))
                        .checked(self.typed_write).disabled(busy || self.preview.is_some())
                        .on_click(cx.listener(|this, checked, _, cx| {this.typed_write = *checked;cx.notify();}))))
                    .child(self.input("list", "List name", 155., cx))
                    .child(self.input("interval", "Poll interval (ms)", 115., cx))
                    .child(
                        Button::new("point-add")
                            .small()
                            .label(tr("Add point"))
                            .icon(IconName::Plus)
                            .disabled(busy || self.editor || self.selected.is_none())
                            .on_click(
                                cx.listener(|this, _, window, cx| this.add_row(window, cx)),
                            ),
                    )
                    .child(
                        Button::new("point-read")
                            .small()
                            .label(tr("Read once"))
                            .disabled(busy || self.editor || !connected || self.selected.is_none())
                            .on_click(cx.listener(|this, _, _, cx| this.start(false, cx))),
                    )
                    .child(
                        Button::new("point-poll")
                            .small()
                            .primary()
                            .label(if self.recovery.pending() {
                                "Cancel recovery"
                            } else if self.running {
                                tr("Stop polling")
                            } else {
                                tr("Start polling")
                            })
                            .disabled(self.writing || self.editor || cell_pending || (!connected && !self.running) || self.selected.is_none())
                            .on_click(cx.listener(|this, _, _, cx| {
                                if this.running {
                                    this.stop(cx);
                                } else {
                                    this.start(true, cx);
                                }
                            })),
                    )
                    .when(self.protocol == ProtocolId::ModbusTcp, |row| row.child(
                        Checkbox::new("point-read-recovery").label(tr("Recover reads"))
                            .checked(self.recover_reads)
                            .disabled(self.writing || self.editor || cell_pending || (self.running && !self.recover_reads))
                            .on_click(cx.listener(|this, enabled: &bool, _, cx| {
                                if !*enabled { this.stop(cx); }
                                this.recover_reads = *enabled;
                                cx.emit(PointListEvent::Command(Box::new(IndustrialCommand::ConfigurePointRecovery(*enabled))));
                                cx.notify();
                            })),
                    ))
                    .child(
                        Button::new("point-save")
                            .small()
                            .label(tr("Save"))
                            .disabled(busy || self.editor || self.preview.is_some())
                            .on_click(cx.listener(|this, _, _, cx| {
                                let result = if this.selected.is_some() {
                                    this.capture_list(cx)
                                } else {
                                    rustman_iot_application::validate_point_lists(&this.drafts)
                                };
                                match result {
                                    Ok(()) => {
                                        cx.emit(PointListEvent::Save);
                                        this.message =
                                            "Save requested; live values are not persisted.".into();
                                    }
                                    Err(e) => this.message = e,
                                }
                                cx.notify();
                            })),
                    ),
            )
            .child(self.management_toolbar(cx))
            .when(self.preview.is_some(), |panel| panel.child(self.render_write_preview(cx)))
            .when(self.editor, |panel| panel.child(
                gpui_kit::component::collapsible::Collapsible::new()
                    .open(true)
                    .content(div().id("point-editor-scroll").h(point_editor_height(window.viewport_size().height))
                            .min_h_0().overflow_y_scrollbar().child(
                        v_flex()
                            .gap_2()
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_end()
                                    .flex_wrap()
                                    .child(self.input("name", "Name", 140., cx))
                                    .child(self.input("target", "Target / address", 190., cx))
                                    .child(self.input("type", "Display / adapter type", 140., cx))
                                    .child(self.input(
                                        "count",
                                        if modbus { "Value count" } else { "Count" },
                                        85.,
                                        cx,
                                    ))
                                    .when(modbus, |row| row.child(self.input("unit", "Unit", 60., cx)))
                                    .child(
                                        Button::new("point-apply")
                                            .small()
                                            .primary()
                                            .label(tr("Apply point"))
                                            .disabled(busy || self.preview.is_some())
                                            .on_click(
                                                cx.listener(|this, _, _, cx| this.apply_point(cx)),
                                            ),
                                    ),
                            )
                            .when(modbus || self.protocol == ProtocolId::OmronFins, |panel| {
                                panel
                                    .child(h_flex().gap_3().items_end().flex_wrap().when(
                                        modbus,
                                        |row| {
                                            row.child(self.input("scale", "Display scale", 95., cx))
                                                .child(self.input("offset", "Display offset", 95., cx))
                                                .child(
                                                    Checkbox::new("point-base")
                                                        .label(tr("One-based offset"))
                                                        .checked(self.one_based)
                                                        .disabled(busy || self.preview.is_some())
                                                        .on_click(cx.listener(|this, v, _, cx| {
                                                            this.one_based = *v;
                                                            cx.notify();
                                                        })),
                                                )
                                                .child(
                                                    Checkbox::new("point-byte-swap")
                                                        .label(tr("Swap register bytes"))
                                                        .checked(self.byte_swap)
                                                        .disabled(busy || self.preview.is_some())
                                                        .on_click(cx.listener(|this, v, _, cx| {
                                                            this.byte_swap = *v;
                                                            cx.notify();
                                                        })),
                                                )
                                        },
                                    ))
                                    .child(
                                        Checkbox::new("point-word-order")
                                            .label(tr("Low word first"))
                                            .checked(self.low_word_first)
                                            .disabled(busy || self.preview.is_some())
                                            .on_click(cx.listener(|this, v, _, cx| {
                                                this.low_word_first = *v;
                                                cx.notify();
                                            })),
                                    )
                            })
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_end()
                                    .flex_wrap()
                                    .child(self.input("write", if modbus && self.typed_write {"Typed scalar value"} else {"Raw write value (JSON)"}, 220., cx))
                                    .child(
                                        Checkbox::new("point-verify")
                                            .label(tr("Read back"))
                                            .checked(self.verify)
                                            .disabled(busy || self.preview.is_some())
                                            .on_click(cx.listener(|this, v, _, cx| {
                                                this.verify = *v;
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        Button::new("point-write-preview")
                                            .small()
                                            .label(tr("Preview write"))
                                            .disabled(busy || !connected)
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                match this.edited_point(cx).and_then(|point| {
                                                    let preview = if this.typed_write && rustman_iot_application::is_modbus(&this.protocol) { rustman_iot_application::preview_engineering_write } else { rustman_iot_application::preview_point_write };
                                                    preview(
                                                        &point,
                                                        &this.protocol,
                                                        &this.value("write", cx),
                                                        this.verify,
                                                    )
                                                }) {
                                                    Ok(preview) => {
                                                        let target = this.selected.and_then(|i| {
                                                            let point = this.edited_point(cx).ok()?;
                                                            this.drafts[i].points.iter().find(|p| **p == point).map(|p|(this.drafts[i].id.clone(),p.id.clone()))
                                                        });
                                                        this.prepare_write_preview(preview, target, cx);
                                                    }
                                                    Err(e) => this.message = e,
                                                }
                                                cx.notify();
                                            })),
                                    )

                            ),
                    )),
            ))
            .child(
                h_flex()
                    .gap_2()
                    .min_w_0()
                    .child(
                        div()
                            .id("point-list-feedback")
                            .flex_1()
                            .min_w_0()
                            .max_h(px(72.))
                            .overflow_y_scrollbar()
                            .child(self.recovery_message.clone().unwrap_or_else(|| tr(&self.message).to_owned()))
                            .when_some(self.samples.values().map(|s| s.received_ms).filter(|t| *t != 0).max(), |panel, time| {
                                let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis();
                                panel.child(div().text_color(cx.theme().muted_foreground)
                                    .child(format!("Last successful receipt: {}s ago", now.saturating_sub(time) / 1000)))
                            }),
                    )
                    .child(
                        Button::new("point-values")
                            .xsmall()
                            .label(tr("Values"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.table.update(cx, |t, cx| t.scroll_to_col(0, cx))
                            })),
                    )
                    .child(
                        Button::new("point-metadata")
                            .xsmall()
                            .label(tr("Raw / Time"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.table.update(cx, |t, cx| t.scroll_to_col(9, cx))
                            })),
                    )
                    .child(
                        Button::new("point-definition-columns")
                            .xsmall()
                            .label(tr("Definitions"))
                            .tooltip(tr("Show Unit, Type, Count, Scale and Offset columns"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.table.update(cx, |t, cx| t.scroll_to_col(14, cx))
                            })),
                    ),
            )
            .when(self.trend.visible() && !self.editor, |panel| panel.child(self.trend.render(window, cx,
                cx.listener(|this, _, _, cx| { this.trend.clear(); cx.notify(); }))))
            .child(div().flex_1().min_h_0().min_w_0().overflow_hidden().child(
                if self.selected.is_none() {
                    v_flex().size_full().items_center().justify_center().gap_2()
                        .child(Icon::new(IconName::FolderOpen).size_8())
                        .child(tr("No point lists yet"))
                        .child(tr("Create an empty list or import client definitions."))
                        .child(self.new_list_button("point-empty-new-list", cx)).into_any_element()
                } else { DataTable::new(&self.table).into_any_element() }
            ))
    }
}
