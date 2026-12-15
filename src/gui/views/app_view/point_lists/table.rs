use super::*;

pub(super) struct PointRow {
    pub selected: bool,
    pub point: Point,
    pub value: String,
    pub raw: String,
    pub status: String,
    pub received: String,
}
pub(super) struct PointTable {
    pub owner: WeakEntity<PointListsView>,
    pub rows: Vec<PointRow>,
    pub busy: bool,
    pub editing: Option<(String, &'static str, Entity<super::super::point_cell::PointCellEditor>)>,
}

impl TableDelegate for PointTable {
    fn columns_count(&self, _: &App) -> usize {
        15
    }
    fn rows_count(&self, _: &App) -> usize {
        self.rows.len()
    }
    fn column(&self, i: usize, _: &App) -> Column {
        let (id, title, width): (_, _, f32) = [
            ("selected", "Select", 55.),
            ("enabled", "Enabled", 65.),
            ("name", "Point", 145.),
            ("target", "Target", 155.),
            ("value", "Last read value", 145.),
            ("write", "Write value", 230.),
            ("status", "Status", 220.),
            ("actions", "Details", 85.),
            ("raw", "Raw value", 160.),
            ("time", "Received (Unix ms)", 180.),
            ("unit", "Unit", 115.),
            ("type", "Type", 165.),
            ("count", "Count", 115.),
            ("scale", "Scale", 130.),
            ("offset", "Offset", 130.),
        ][i];
        let width = if self.editing.as_ref().is_some_and(|(_, field, _)| *field == id) { width.max(260.) } else { width };
        Column::new(id, tr(title))
            .width(px(width))
            .movable(false)
            .selectable(false)
    }
    fn context_menu(&mut self, row: usize, menu: gpui_kit::component::menu::PopupMenu,
        window: &mut Window, cx: &mut Context<TableState<Self>>) -> gpui_kit::component::menu::PopupMenu {
        use gpui_kit::component::menu::PopupMenuItem;
        let Some(data) = self.rows.get(row) else { return menu; };
        // Focus before the deferred menu is prepainted, not midway through the a11y frame.
        window.focus(&menu.focus_handle(cx), cx);
        let id = data.point.id.clone();
        let copy_id = id.clone();
        let owner = self.owner.clone();
        let copy_owner = owner.clone();
        menu.item(PopupMenuItem::new(tr("Copy point definition")).disabled(self.busy || self.editing.is_some())
            .on_click(move |_, window, cx| { let _ = copy_owner.update(cx, |this, cx| {
                this.mutate(PointEdit::Duplicate(BTreeSet::from([copy_id.clone()])), Some(window), cx);
            }); }))
            .separator()
            .item(PopupMenuItem::new(tr("Delete point definition...")).disabled(self.busy || self.editing.is_some())
                .on_click(move |_, _, cx| { let _ = owner.update(cx, |this, cx| {
                    if this.running || this.writing || this.editor { return; }
                    cx.emit(PointListEvent::Delete(PointEdit::Delete(BTreeSet::from([id.clone()]))));
                }); }))
    }

    fn render_td(
        &mut self,
        row: usize,
        col: usize,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let data = &self.rows[row];
        let owner = self.owner.clone();
        let point = data.point.clone();
        if col == 0 {
            return Checkbox::new(("point-selected", row)).checked(data.selected).disabled(self.editing.is_some())
                .on_click(move |checked, _, cx| {
                    let _ = owner.update(cx, |this, cx| {
                        if *checked { this.selected_points.insert(point.id.clone()); }
                        else { this.selected_points.remove(&point.id); }
                        this.refresh(cx);
                    });
                }).into_any_element();
        }
        let field = match col {
            2 => Some(("name", point.name.clone())),
            3 => Some(("target", point.target.clone())),
            5 => Some(("write", "Write...".into())),
            10 => Some(("unit", point.unit.to_string())),
            11 => Some(("type", point.data_type.clone())),
            12 => Some(("count", point.count.to_string())),
            13 => Some(("scale", point.scale.clone())),
            14 => Some(("offset", point.offset.clone())),
            _ => None,
        };
        if let Some((field, text)) = field {
            if let Some((id, key, editor)) = &self.editing {
                if id == &point.id && *key == field { return editor.clone().into_any_element(); }
            }
            let can_write = owner.upgrade().is_some_and(|owner| {
                let view = owner.read(cx);
                view.connected.as_ref() == Some(&view.protocol) && point.enabled &&
                    (!rustman_iot_application::is_modbus(&view.protocol) || point.modbus_range()
                        .is_ok_and(|range| matches!(range.area.as_str(), "holding" | "coil")))
            });
            return Button::new(("point-cell", row * 16 + col)).xsmall().ghost().w_full()
                .label(text).disabled(self.busy || (field == "write" && !can_write))
                .tooltip(if field == "write" { "Typed mode: Enter previews; Confirm sends once. Raw mode: Enter sends raw JSON once. No retry or physical-actuation guarantee." }
                    else { "Definition only: Enter applies to draft, Escape cancels, Save persists. No remote write is sent." })
                .on_click(move |_, window, cx| { let _ = owner.update(cx, |this, cx| {
                    this.edit_cell(point.clone(), field, window, cx);
                }); }).into_any_element();
        }
        let col = col - 1;
        if col == 3 {
            let value = data.value.clone();
            return h_flex().min_w_0().gap_1().items_center()
                .child(div().flex_1().min_w_0().truncate().child(value))
                .child(Button::new(("point-trend", row)).xsmall().ghost().label(tr("Trend"))
                    .tooltip("Toggle this point in up to four independent trends; no extra reads")
                    .on_click(move |_, _, cx| {
                        let _ = owner.update(cx, |this, cx| {
                            this.message = match this.trend.toggle(point.id.clone(), point.name.clone()) {
                                Ok(true) => "Trend added; start acquisition separately".into(),
                                Ok(false) => "Trend removed".into(), Err(error) => error.into(),
                            };
                            cx.notify();
                        });
                    })).into_any_element();
        }
        if col == 0 {
            return Checkbox::new(("point-enabled", row))
                .checked(point.enabled)
                .disabled(self.busy || self.editing.is_some())
                .on_click(move |enabled, _, cx| {
                    let _ = owner.update(cx, |this, cx| {
                        this.mutate(PointEdit::Enabled(BTreeSet::from([point.id.clone()]), *enabled), None, cx);
                    });
                })
                .into_any_element();
        }
        if col == 5 {
            let limited = |value: &str| {
                let preview: String = value.chars().take(2048).collect();
                if preview.len() < value.len() { format!("{preview}\n[Preview limited]") } else { preview }
            };
            let details = format!("Point: {}\nTarget: {}\nUnit: {}\nType: {}\nStatus: {}\nReceived (local Unix ms): {}\n\nLast read value\n{}\n\nRaw value returned by adapter (not a frame capture)\n{}\n\nInspection sends no read or write. A write acknowledgment is not physical actuation or readback. Per-operation duration is unavailable in this point snapshot.",
                point.name, point.target, point.unit, point.data_type, limited(&data.status),data.received,limited(&data.value),limited(&data.raw));
            let label = data.status.clone();
            return Button::new(("point-error-details", row))
                .xsmall()
                .ghost()
                .label(label)
                .tooltip("Inspect retained read state and last write outcome; no device I/O")
                .on_click(move |_, window, cx| {
                    use gpui_kit::component::WindowExt as _;
                    let handle = window.window_handle();
                    let text: SharedString = markdown_code_block("text", &details).into();
                    cx.defer(move |cx| {
                        let _ = cx.update_window(handle, move |_, window, cx| {
                            let text = text.clone();
                            let id = ElementId::Name(format!("point-outcome-{}",uuid::Uuid::new_v4()).into());
                            window.open_dialog(cx,move |dialog,window,_| {
                                let layout = ui_layout::DialogLayout::new(window.viewport_size(),px(720.));
                                layout.frame(dialog).title(tr("Retained point outcome"))
                                    .child(layout.pane(px(360.)).child(gpui_kit::component::text::TextView::markdown(id.clone(),text.clone()).scrollable(true).selectable(true)))
                            });
                        });
                    });
                })
                .into_any_element();
        }
        if col == 6 {
            return Button::new(("point-details", row)).xsmall().ghost().label(tr("Advanced"))
                .disabled(self.busy || self.editing.is_some()).on_click(move |_, window, cx| {
                    let _ = owner.update(cx, |this, cx| this.edit(Some(point.clone()), window, cx));
                }).into_any_element();
        }
        let value = match col {
            1 => data.point.name.clone(),
            2 => format!("{} / {}", data.point.target, data.point.unit),
            3 => data.value.clone(),
            5 => data.status.clone(),
            7 => data.raw.clone(),
            8 => data.received.clone(),
            _ => String::new(),
        };
        div().text_xs().truncate().child(value).into_any_element()
    }
}
