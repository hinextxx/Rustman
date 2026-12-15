use super::super::point_cell::PointCellEditor;
use super::*;
use rustman_iot_api::simulation::SimulationAction;

impl RustmanAppView {
    pub(in crate::gui::views::app_view) fn service_inspector_dirty(&self, cx: &App) -> bool {
        let mode = self.local_services.active_industrial_kind;
        let Some(point) = self.local_services.selected_industrial_point
            .and_then(|index| self.local_services.industrial_points.get(&mode)?.get(index))
        else { return false; };
        [
            (&self.local_services.industrial_point_device_input, &point.device_id),
            (&self.local_services.industrial_point_name_input, &point.name),
            (&self.local_services.industrial_point_target_input, &point.target),
            (&self.local_services.industrial_point_type_input, &point.data_type),
            (&self.local_services.industrial_point_value_input, &point.value),
        ].iter().any(|(input, value)| input.read(cx).value().as_str() != value.as_str())
            || self.local_services.industrial_point_enabled != point.enabled
            || (self.local_services.industrial_point_access_select.read(cx).selected_value().copied()
                == Some("Read / Write")) != point.writable
            || self.local_services.simulation.candidate_rule(cx).as_ref() != Ok(&point.simulation)
    }

    pub(in crate::gui::views::app_view) fn edit_service_cell(
        &mut self,
        point: IndustrialSimulatorPointDraft,
        field: &'static str,
        value: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if field == "access" && !super::super::industrial::capabilities::editable_access(self.local_services.active_industrial_kind) {
            self.set_local_error_message(super::super::industrial::capabilities::service_limits(self.local_services.active_industrial_kind), cx);
            return;
        }
        if field != "live" && self.service_inspector_dirty(cx) {
            self.set_local_error_message("Apply or discard Advanced edits before editing a table cell", cx);
            return;
        }
        if self
            .local_services
            .industrial_points_table
            .read(cx)
            .delegate()
            .editing
            .is_some()
        {
            self.set_local_error_message("Submit or cancel the current cell first", cx);
            return;
        }
        let scope = self.industrial_point_scope(cx);
        let instance = self.industrial.simulator.as_ref().map(|s| s.id.clone());
        if field != "live" {
            if let Err(error) = self.check_industrial_point_scope(&scope, cx) {
                self.set_local_error_message(error, cx);
                return;
            }
        }
        let mode = self.local_services.active_industrial_kind;
        let choices = match field {
            "access" => vec!["Read only".into(), "Read / Write".into()],
            "type" => service_types(mode).iter().map(|s| (*s).into()).collect(),
            "value" | "live" if matches!(point.data_type.trim().to_ascii_lowercase().as_str(), "bool" | "boolean" | "bit") => vec!["false".into(), "true".into()],
            _ => Vec::new(),
        };
        let owner = cx.entity().downgrade();
        let cancel_owner = owner.clone();
        let id = point.id.clone();
        let edit = cx.new(|cx| PointCellEditor::new(value, choices,
            if field == "live" { "Set runtime value once; initial value is unchanged" }
            else { "Apply definition to draft; Save explicitly to persist" },
            move |value, window, cx| owner.update(cx, |this, cx| {
                let result: Result<(), String> = (|| {
                    if this.workspaces.frozen || this.workspaces.recovery || this.industrial_point_scope(cx) != scope {
                        return Err("Workspace or definitions changed; cancel and reopen the cell".into());
                    }
                    if field == "live" {
                        if this.industrial.simulator.as_ref().map(|s| &s.id) != instance.as_ref() {
                            return Err("Service instance changed; reopen the cell".into());
                        }
                        this.submit_service_cell_value(&point.id, &point.data_type, value, cx)?;
                    } else {
                        let mut updated = point.clone();
                        match field {
                            "device" => updated.device_id = value.into(), "name" => updated.name = value.into(),
                            "target" => updated.target = value.into(), "type" => updated.data_type = value.into(),
                            "value" => updated.value = value.into(), "access" => updated.writable = value == "Read / Write",
                            _ => return Err("Unknown service point field".into()),
                        }
                        let points = definitions::replaced(&scope.profile.points, &point.id, updated, mode.key())
                            .map_err(|error| if field == "type" {
                                format!("{error}. Use Advanced when type and initial value must change together.")
                            } else { error })?;
                        this.admit_industrial_points(&scope, points, cx)?;
                        this.sync_industrial_simulator_table(cx);
                        if let Some(index) = this.local_services.industrial_points[&mode].iter().position(|p| p.id == point.id) {
                            this.select_industrial_simulator_point(index, window, cx);
                        }
                        this.set_local_toast_message("Cell applied to draft; Save to persist the profile", cx);
                    }
                    this.cancel_service_cell(cx);
                    this.local_services.industrial_points_table.read(cx).focus_handle(cx).focus(window, cx);
                    Ok(())
                })();
                if let Err(error) = &result { this.set_local_error_message(error.clone(), cx); }
                result
            }).unwrap_or_else(|_| Err("Service workspace closed".into())),
            move |window, cx| { let _ = cancel_owner.update(cx, |this, cx| {
                this.cancel_service_cell(cx);
                this.local_services.industrial_points_table.read(cx).focus_handle(cx).focus(window, cx);
            }); },
            window, cx));
        self.local_services
            .industrial_points_table
            .update(cx, |table, cx| {
                let row = table.delegate().visible_position(&id);
                let column = match field {
                    "device" => 1, "name" => 2, "target" => 3, "type" => 4, "value" => 5,
                    "live" if table.delegate().is_live_view() => 3,
                    "live" => 6, "access" => table.delegate().last_column_index(), _ => 1,
                };
                table.delegate_mut().editing = Some((id, field, edit));
                table.refresh(cx);
                table.scroll_to_col(column, cx);
                if let Some(row) = row { table.scroll_to_row(row, cx); }
                cx.notify();
            });
        cx.notify();
    }

    pub(in crate::gui::views::app_view) fn cancel_service_cell(&mut self, cx: &mut Context<Self>) {
        self.local_services
            .industrial_points_table
            .update(cx, |table, cx| {
                table.delegate_mut().editing = None;
                table.refresh(cx);                cx.notify();
            });
        cx.notify();
    }

    fn submit_service_cell_value(
        &mut self,
        id: &str,
        kind: &str,
        value: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if self.industrial.service_pending || self.local_services.simulation.pending {
            return Err("Wait for the pending service action".into());
        }
        let service = self
            .industrial
            .simulator
            .as_ref()
            .ok_or("Start the service first")?;
        let control = rustman_iot_application::simulation::control::prepare(
            self.local_services.simulation.snapshot.as_ref(),
            &self.local_services.industrial_points[&self.local_services.active_industrial_kind],
            &[id.to_string()],
            SimulationAction::SetValue {
                value: parse_simulator_point_value(kind, value)?,
            },
        )?;
        self.industrial
            .runtime
            .send(IndustrialCommand::ControlSimulation {
                simulator_id: service.id.clone(),
                control,
            })?;
        self.local_services.simulation.pending = true;
        self.set_local_toast_message("Runtime update submitted; initial value unchanged. Protocol notifications depend on qualified support.", cx);
        Ok(())
    }

    pub(in crate::gui::views::app_view) fn service_row_action(
        &mut self,
        id: &str,
        action: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .local_services
            .industrial_points_table
            .read(cx)
            .delegate()
            .editing
            .is_some()
        {
            self.set_local_error_message("Submit or cancel the current cell first", cx);
            return;
        }
        match action {
            "delete" => self.confirm_industrial_point_deletion(HashSet::from([id.into()]), cx),
            "copy" => self.duplicate_industrial_points(HashSet::from([id.into()]), window, cx),
            _ => {
                let points = &self.local_services.industrial_points
                    [&self.local_services.active_industrial_kind];
                if let Some(index) = points.iter().position(|p| p.id == id) {
                    self.select_industrial_simulator_point(index, window, cx);
                    self.local_services
                        .industrial_points_table
                        .update(cx, |table, cx| {
                            table.delegate_mut().details_open = true;
                            cx.notify();
                        });
                    cx.notify();
                }
            }
        }
    }
}

fn service_types(mode: IndustrialMode) -> &'static [&'static str] {
    match mode {
        IndustrialMode::Modbus => &[
            "bool", "uint16", "int16", "uint32", "int32", "uint64", "int64", "float32", "float64",
        ],
        IndustrialMode::OpcUa => &[
            "bool", "byte", "int16", "uint16", "int32", "uint32", "int64", "uint64", "float",
            "double", "string", "bytes",
        ],
        IndustrialMode::Bacnet => &[
            "bool", "int32", "uint32", "real", "double", "string", "bytes",
        ],
        IndustrialMode::EthernetIp => {
            &["bool", "dint", "real", "string", "udt", "dint[]", "real[]"]
        }
        IndustrialMode::Iec104 => &["bool", "double-point", "int16", "float32"],
        IndustrialMode::Dlt645 => &["float64", "bytes"],
        _ => &[
            "bool", "byte", "uint16", "int16", "uint32", "int32", "uint64", "int64", "float32",
            "float64", "bytes",
        ],
    }
}

pub(in crate::gui::views::app_view) fn service_edit_value(value: &DataValue) -> String {
    match value {
        DataValue::Text(text) => text.clone(),
        DataValue::Bytes(bytes) => bytes
            .iter()
            .map(u8::to_string)
            .collect::<Vec<_>>()
            .join(" "),
        _ => industrial_value_text(value),
    }
}
