use super::*;
pub(super) enum RowAction {
    Device(u32),
    Add(String),
    Remove(String),
    Unsubscribe(String),
    None,
}
pub(super) struct Row {
    pub cells: [String; 4],
    pub action: RowAction,
}
pub(super) struct PropertyTable {
    pub owner: WeakEntity<BacnetWorkspaceView>,
    pub rows: Vec<Row>,
    pub busy: bool,
}

pub(super) fn rows(view: &BacnetWorkspaceView) -> Vec<Row> {
    if view.tab == 0 {
        let mut rows = view
            .devices
            .devices
            .iter()
            .map(|d| Row {
                cells: [
                    format!("Device {}", d.instance),
                    format!("{}:{}", d.host, d.port),
                    format!("Vendor {}", d.vendor),
                    String::new(),
                ],
                action: RowAction::Device(d.instance),
            })
            .collect::<Vec<_>>();
        rows.extend(view.objects.properties.iter().map(|p| {
            Row {
                cells: [
                    p.value.as_ref().and_then(rustman_iot_application::bacnet_object_target)
                        .unwrap_or_else(|| p.target.clone()),
                    p.value
                        .as_ref()
                        .map_or_else(String::new, |v| format!("{v:?}")),
                    p.error.clone().unwrap_or_else(|| "Object".into()),
                    String::new(),
                ],
                action: p
                    .value
                    .as_ref()
                    .and_then(rustman_iot_application::bacnet_object_target)
                    .map_or(RowAction::None, RowAction::Add),
            }
        }));
        return rows;
    }
    let properties = if view.tab == 2 {
        &view.cov.properties
    } else {
        &view.values.properties
    };
    let targets = if view.tab == 2 {
        view.cov.leases.iter().map(|l| l.target.clone()).collect()
    } else {
        view.draft.properties.clone()
    };
    targets
        .into_iter()
        .map(|target| {
            let property = properties.iter().find(|p| p.target == target);
            let status = if view.tab == 2 {
                view.cov
                    .leases
                    .iter()
                    .find(|l| l.target == target)
                    .map_or_else(String::new, |l| {
                        let expiry = l.remaining_ms.map_or_else(
                            || "auto-renew; expiry unknown".into(),
                            |ms| format!("local estimate {} s remaining", ms.div_ceil(1000)),
                        );
                        format!("{}; process {}; requested {} s; {expiry}", l.state, l.process_id, l.requested_lifetime_s)
                    })
            } else if !view.connected {
                "Inactive".into()
            } else if let Some(error) = &view.read_error {
                format!("Stale: {error}")
            } else if property.is_none() {
                "Not read".into()
            } else {
                "Observed (non-atomic)".into()
            };
            Row {
                cells: [
                    target.clone(),
                    property
                        .and_then(|p| p.value.as_ref())
                        .map_or_else(|| "--".into(), |v| format!("{v:?}")),
                    property.and_then(|p| p.error.clone()).unwrap_or(status),
                    property.map_or_else(String::new, |p| p.received_ms.to_string()),
                ],
                action: if view.tab == 2 {
                    RowAction::Unsubscribe(target)
                } else {
                    RowAction::Remove(target)
                },
            }
        })
        .collect()
}
impl TableDelegate for PropertyTable {
    fn columns_count(&self, _: &App) -> usize {
        5
    }
    fn rows_count(&self, _: &App) -> usize {
        self.rows.len()
    }
    fn column(&self, i: usize, _: &App) -> Column {
        let (id, label, width) = [
            ("target", "Object / property", 235.),
            ("value", "Value / endpoint", 220.),
            ("state", "State", 215.),
            ("time", "Received (Unix ms)", 170.),
            ("action", "", 115.),
        ][i];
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
        let data = &self.rows[row];
        let owner = self.owner.clone();
        if col == 4 {
            let (label, target, device, remove, unsubscribe) = match &data.action {
                RowAction::Device(id) => ("Use device", String::new(), Some(*id), false, false),
                RowAction::Add(target) => ("Add property", target.clone(), None, false, false),
                RowAction::Remove(target) => ("Remove", target.clone(), None, true, false),
                RowAction::Unsubscribe(target) => ("Unsubscribe", target.clone(), None, false, true),
                RowAction::None => return div().into_any_element(),
            };
            return Button::new(("bacnet-row-action", row))
                .xsmall()
                .label(label)
                .disabled(self.busy)
                .on_click(move |_, window, cx| {
                    let _ = owner.update(cx, |this, cx| {
                        if this.pending.is_some() || this.polling { return; }
                        if let Some(id) = device {
                            this.fields["device"].update(cx, |input, cx| {
                                input.set_value(id.to_string(), window, cx)
                            });
                            if let Some(device) =
                                this.devices.devices.iter().find(|d| d.instance == id)
                            {
                                cx.emit(BacnetWorkspaceEvent::UseDevice {
                                    host: device.host.clone(),
                                    port: device.port,
                                });
                            }
                        } else if unsubscribe {
                            this.execute(BacnetCommand::Unsubscribe { target: target.clone() }, cx);
                        } else if remove {
                            this.draft.properties.retain(|p| p != &target);
                            this.refresh(cx);
                        } else {
                            this.fields["target"].update(cx, |input, cx| {
                                input.set_value(target.clone(), window, cx)
                            });
                            this.add(target.clone(), cx);
                        }
                    });
                })
                .into_any_element();
        }
        let content = data.cells[col].clone();
        Button::new(("bacnet-cell", row * 5 + col))
            .ghost()
            .xsmall()
            .label(content.clone())
            .tooltip(content.clone())
            .on_click(move |_, _, cx| {
                let _ = owner.update(cx, |this, cx| {
                    this.message = content.clone();
                    cx.notify();
                });
            })
            .into_any_element()
    }
}
