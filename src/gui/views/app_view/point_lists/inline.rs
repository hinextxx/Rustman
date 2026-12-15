use super::super::point_cell::PointCellEditor;
use super::*;

impl PointListsView {
    pub(super) fn add_row(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let result = (|| {
            self.authoring_scope(cx)?;
            let i = self.selected.ok_or("Select a point list first")?;
            let point = Point {
                id: uuid::Uuid::new_v4().to_string(),
                enabled: false,
                ..self.new_point()
            };
            let drafts = point_management::apply_form(
                &self.drafts,
                &self.drafts[i].id,
                self.value("list", cx),
                self.value("interval", cx)
                    .parse()
                    .map_err(|_| "Invalid poll interval")?,
                Some(point.clone()),
                None,
            )?;
            self.drafts = drafts;
            self.search
                .update(cx, |input, cx| input.set_value("", window, cx));
            self.refresh(cx);
            self.table.update(cx, |table, cx| {
                if let Some(index) = table
                    .delegate()
                    .rows
                    .iter()
                    .position(|row| row.point.id == point.id)
                {
                    table.scroll_to_row(index, cx);
                    table.scroll_to_col(2, cx);
                }
            });
            self.edit_cell(point, "name", window, cx);
            Ok::<(), String>(())
        })();
        if let Err(error) = result {
            self.message = error;
            cx.notify();
        }
    }

    pub(super) fn edit_cell(
        &mut self,
        point: Point,
        field: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.has_cell_edit(cx) {
            self.message = "Submit or cancel the current cell first.".into();
            cx.notify();
            return;
        }
        let scope = match self.exchange_scope(cx) {
            Ok(scope) => scope,
            Err(error) => {
                self.message = error;
                cx.notify();
                return;
            }
        };
        let typed_write = self.typed_write && rustman_iot_application::is_modbus(&self.protocol);
        let value = match field {
            "name" => point.name.clone(),
            "target" => point.target.clone(),
            "type" => point.data_type.clone(),
            "unit" => point.unit.to_string(),
            "count" => point.count.to_string(),
            "scale" => point.scale.clone(),
            "offset" => point.offset.clone(),
            "write" if typed_write && point.data_type == "bool" => "false".into(),
            "write" => String::new(),
            _ => return,
        };
        let choices = if field == "type" {
            POINT_TYPES.iter().map(|s| (*s).to_string()).collect()
        } else if field == "write" && typed_write && point.data_type == "bool" {
            vec!["false".into(), "true".into()]
        } else {
            Vec::new()
        };
        let owner = cx.entity().downgrade();
        let cancel_owner = owner.clone();
        let id = point.id.clone();
        let edit = cx.new(|cx| {
            PointCellEditor::new(
                value,
                choices,
                if field == "write" && typed_write {
                    "Preview typed write (Enter). Confirm raw registers separately; no retry."
                } else if field == "write" {
                    "Write once and read back (Enter). Raw JSON; no retry."
                } else {
                    "Apply to draft (Enter); Save explicitly to persist"
                },
                move |value, window, cx| {
                    owner
                        .update(cx, |this, cx| {
                            let result = this.commit_cell(&scope, &point, field, value, cx);
                            if let Err(error) = &result {
                                this.message = error.clone();
                                cx.notify();
                            } else {
                                this.table.read(cx).focus_handle(cx).focus(window, cx);
                            }
                            result
                        })
                        .unwrap_or_else(|_| Err("Point workspace closed".into()))
                },
                move |window, cx| {
                    let _ = cancel_owner.update(cx, |this, cx| {
                        this.cancel_cell(cx);
                        this.message =
                            "Cell edit cancelled; draft unchanged. No operation was sent.".into();
                        this.table.read(cx).focus_handle(cx).focus(window, cx);
                    });
                },
                window,
                cx,
            )
        });
        self.table.update(cx, |table, cx| {
            let row = table.delegate().rows.iter().position(|row| row.point.id == id);
            table.delegate_mut().editing = Some((id, field, edit));
            table.refresh(cx);
            let column = match field { "name" => 2, "target" => 3, "write" => 5, "unit" => 10, "type" => 11, "count" => 12, "scale" => 13, "offset" => 14, _ => 2 };
            table.scroll_to_col(column, cx);
            if let Some(row) = row { table.scroll_to_row(row, cx); }
            cx.notify();
        });
        self.message = if field == "write" && typed_write {
            "Enter previews the converted registers only. Confirm write sends once; Escape cancels. Scaling is not inverted.".into()
        } else if field == "write" {
            "Enter submits one raw JSON write with read-back. Blur never sends; Escape cancels. Last read value stays unchanged.".into()
        } else {
            "Edit cell: Enter applies to the draft; Escape cancels. Save persists definitions."
                .into()
        };
        cx.notify();
    }

    fn commit_cell(
        &mut self,
        scope: &PointExchangeScope,
        original: &Point,
        field: &str,
        value: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if &self.exchange_scope(cx)? != scope {
            return Err("Connection or definitions changed; cancel and reopen the cell".into());
        }
        let i = self.selected.ok_or("Select a list first")?;
        if field == "write" {
            if self.connected.as_ref() != Some(&self.protocol) {
                return Err("Connect to this protocol first".into());
            }
            if self.typed_write && rustman_iot_application::is_modbus(&self.protocol) {
                let preview = rustman_iot_application::preview_engineering_write(original, &self.protocol, value, true)?;
                self.cancel_cell(cx);
                self.prepare_write_preview(preview, Some((self.drafts[i].id.clone(), original.id.clone())), cx);
                return Ok(());
            }
            let preview = rustman_iot_application::preview_point_write(
                original,
                &self.protocol,
                value,
                true,
            )?;
            self.cancel_cell(cx);
            self.stop(cx);
            let run_id = uuid::Uuid::new_v4().to_string();
            self.run_id = Some(run_id.clone());
            self.cancel = Default::default();
            self.writing = true;
            let target = (self.drafts[i].id.clone(), original.id.clone());
            self.write_feedback.insert(target.clone(), "Pending; no retry".into());
            self.write_target = Some(target);
            self.message = format!(
                "Writing {} once; no automatic retry. Read-back does not prove physical actuation.",
                original.target
            );
            cx.emit(PointListEvent::Command(Box::new(
                IndustrialCommand::WritePoint {
                    protocol: self.protocol.clone(),
                    run_id,
                    preview,
                    cancel: self.cancel.clone(),
                },
            )));
        } else {
            let mut point = original.clone();
            match field {
                "name" => point.name = value.into(),
                "target" => point.target = value.into(),
                "type" => point.data_type = value.into(),
                "unit" => point.unit = value.parse().map_err(|_| "Invalid unit")?,
                "count" => point.count = value.parse().map_err(|_| "Invalid count")?,
                "scale" => point.scale = value.into(),
                "offset" => point.offset = value.into(),
                _ => return Err("Unknown point field".into()),
            }
            self.drafts = point_management::apply_form(
                &self.drafts,
                &self.drafts[i].id,
                self.value("list", cx),
                self.value("interval", cx)
                    .parse()
                    .map_err(|_| "Invalid poll interval")?,
                Some(point),
                Some(&original.id),
            )?;
            self.cancel_cell(cx);
            self.samples.remove(&original.id);
            self.write_feedback.remove(&(self.drafts[i].id.clone(), original.id.clone()));
            self.fresh.remove(&original.id);
            self.trend.clear();
            self.message =
                "Cell applied to draft; Save to persist. No network operation was sent.".into();
        }
        self.refresh(cx);
        Ok(())
    }

    pub(super) fn cancel_cell(&mut self, cx: &mut Context<Self>) {
        self.table.update(cx, |table, cx| {
            table.delegate_mut().editing = None;
            table.refresh(cx);            cx.notify();
        });
        cx.notify();
    }
}
