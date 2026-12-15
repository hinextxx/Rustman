use super::*;

impl RustmanAppView {
    pub(in crate::gui::views::app_view) fn toggle_industrial_simulator_point_selection(&mut self, cx: &mut Context<Self>) {
        let Some(index) = self.local_services.selected_industrial_point else {
            self.set_local_error_message("Select a simulator data point first", cx);
            return;
        };
        let mode = self.local_services.active_industrial_kind;
        let Some(id) = self.local_services.industrial_points.get(&mode)
            .and_then(|points| points.get(index)).map(|point| point.id.clone()) else { return; };
        let checked = !self.local_services.selected_industrial_points.contains(&id);
        self.set_industrial_point_checked(&id, checked, cx);
    }

    pub(in crate::gui::views::app_view) fn set_industrial_point_checked(&mut self, id: &str, checked: bool, cx: &mut Context<Self>) {
        let mode = self.local_services.active_industrial_kind;
        if !self.local_services.industrial_points.get(&mode)
            .is_some_and(|points| points.iter().any(|point| point.id == id)) { return; }
        if checked { self.local_services.selected_industrial_points.insert(id.to_string()); }
        else { self.local_services.selected_industrial_points.remove(id); }
        self.sync_industrial_point_selection(cx);
    }

    pub(in crate::gui::views::app_view) fn sync_industrial_point_selection(&mut self, cx: &mut Context<Self>) {
        let selection = self.local_services.selected_industrial_points.clone();
        self.local_services.industrial_points_table.update(cx, |table, cx| {
            table.delegate_mut().set_selection(selection);
            cx.notify();
        });
        cx.notify();
    }

    pub(in crate::gui::views::app_view) fn select_all_industrial_simulator_points(&mut self, cx: &mut Context<Self>) {
        let mode = self.local_services.active_industrial_kind;
        self.local_services.selected_industrial_points = self
            .local_services
            .industrial_points
            .get(&mode)
            .map_or_else(Default::default, |points| points.iter().enumerate()
                .filter(|(_, point)| point.enabled && point.simulation != rustman_iot_api::simulation::SimulationRule::Static)
                .map(|(_, point)| point.id.clone()).collect());
        self.sync_industrial_point_selection(cx);
    }

    pub(in crate::gui::views::app_view) fn clear_industrial_simulator_point_selection(&mut self, cx: &mut Context<Self>) {
        self.local_services.selected_industrial_points.clear();
        self.sync_industrial_point_selection(cx);
    }

    pub(in crate::gui::views::app_view) fn select_all_industrial_points_for_editing(&mut self, cx: &mut Context<Self>) {
        let mode = self.local_services.active_industrial_kind;
        self.local_services.selected_industrial_points = self
            .local_services
            .industrial_points
            .get(&mode)
            .map_or_else(Default::default, |points| points.iter().map(|point| point.id.clone()).collect());
        self.sync_industrial_point_selection(cx);
    }

    pub(in crate::gui::views::app_view) fn set_industrial_table_view(
        &mut self,
        view: industrial::table::IndustrialTableView,
        cx: &mut Context<Self>,
    ) {
        if self.local_services.industrial_points_table.read(cx).delegate().editing.is_some() {
            self.set_local_error_message("Submit or cancel the current cell first", cx);
            return;
        }
        self.local_services.industrial_points_table.update(cx, |table, cx| {
            table.delegate_mut().set_view(view);
            table.refresh(cx);
        });
    }

    pub(in crate::gui::views::app_view) fn add_industrial_simulator_point(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.modbus_transport_locked(true) {
            self.set_local_error_message(
                "Stop the industrial simulator before editing its data model",
                cx,
            );
            return;
        }
        let mode = self.local_services.active_industrial_kind;
        let count = self.local_services.industrial_points.get(&mode).map_or(0, Vec::len);
        if let Err(error) = validate_industrial_point_count(count, 1) {
            self.set_local_error_message(error, cx);
            return;
        }
        let scope = self.industrial_point_scope(cx);
        let index = scope.profile.points.len();
        let result = definitions::added(&scope.profile.points, new_simulator_point(mode, index), mode.key())
            .and_then(|points| self.admit_industrial_points(&scope, points, cx));
        if let Err(error) = result { self.set_local_error_message(error, cx); return; }
        self.sync_industrial_simulator_table(cx);
        self.select_industrial_simulator_point(index, window, cx);
        self.local_services
            .industrial_points_table
            .update(cx, |table, cx| { if let Some(index) = table.delegate().source_to_visible(index) { table.set_selected_row(index, cx); } else { table.clear_selection(cx); } });
        self.schedule_gui_session_save(cx);
    }

    pub(in crate::gui::views::app_view) fn duplicate_industrial_simulator_point(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.modbus_transport_locked(true) {
            self.set_local_error_message(
                "Stop the industrial simulator before editing its data model",
                cx,
            );
            return;
        }
        let mode = self.local_services.active_industrial_kind;
        let ids = self.local_services.selected_industrial_point
            .and_then(|index| self.local_services.industrial_points.get(&mode)?.get(index))
            .map(|point| point.id.clone()).into_iter().collect();
        self.duplicate_industrial_points(ids, window, cx);
    }

    pub(in crate::gui::views::app_view) fn delete_selected_industrial_simulator_points(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ids = self.local_services.selected_industrial_points.clone();
        self.confirm_industrial_point_deletion(ids, cx);
    }

    pub(in crate::gui::views::app_view) fn delete_industrial_simulator_point(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mode = self.local_services.active_industrial_kind;
        let ids = self.local_services.selected_industrial_point
            .and_then(|index| self.local_services.industrial_points.get(&mode)?.get(index))
            .map(|point| point.id.clone()).into_iter().collect();
        self.confirm_industrial_point_deletion(ids, cx);
    }

    pub(in crate::gui::views::app_view) fn apply_industrial_simulator_point(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.modbus_transport_locked(true) {
            self.set_local_error_message(
                "Stop the industrial simulator before editing its data model",
                cx,
            );
            return;
        }
        let Some(index) = self.local_services.selected_industrial_point else {
            self.set_local_error_message("Select or add a simulator data point first", cx);
            return;
        };
        let device_id = self
            .local_services
            .industrial_point_device_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let name = self
            .local_services
            .industrial_point_name_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let target = self
            .local_services
            .industrial_point_target_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let data_type = self
            .local_services
            .industrial_point_type_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        let value = self
            .local_services
            .industrial_point_value_input
            .read(cx)
            .value()
            .to_string();
        if device_id.is_empty() || name.is_empty() || target.is_empty() || data_type.is_empty() {
            self.set_local_error_message(
                "Simulator device, name, target, and data type are required",
                cx,
            );
            return;
        }
        if let Err(error) = parse_simulator_point_value(&data_type, &value) {
            self.set_local_error_message(error, cx);
            return;
        }
        let simulation = match self.local_services.simulation.rule(&data_type, &value, if self.local_services.active_industrial_kind == IndustrialMode::Iec104 { 500 } else { 100 }, cx) {
            Ok(rule) => rule,
            Err(error) => { self.set_local_error_message(error, cx); return; }
        };
        let writable = self
            .local_services
            .industrial_point_access_select
            .read(cx)
            .selected_value().copied() == Some("Read / Write");
        let mode = self.local_services.active_industrial_kind;
        let scope = self.industrial_point_scope(cx);
        let Some(original) = scope.profile.points.get(index) else {
            self.set_local_error_message("The focused point no longer exists", cx); return;
        };
        let point = IndustrialSimulatorPointDraft {
            id: original.id.clone(), device_id, name, target, data_type, value,
            writable: writable && mode != IndustrialMode::Dlt645,
            enabled: self.local_services.industrial_point_enabled, simulation,
        };
        let result = definitions::replaced(&scope.profile.points, &original.id, point, mode.key())
            .and_then(|points| self.admit_industrial_points(&scope, points, cx));
        if let Err(error) = result { self.set_local_error_message(error, cx); return; }
        self.sync_industrial_simulator_table(cx);
        self.select_industrial_simulator_point(index, window, cx);
        self.schedule_gui_session_save(cx);
        self.set_local_toast_message("Simulator data point updated", cx);
    }

    pub(in crate::gui::views::app_view) fn reset_industrial_simulator_points(
        &mut self, _window: &mut Window, cx: &mut Context<Self>,
    ) {
        self.confirm_industrial_point_reset(cx);
    }

    pub(in crate::gui::views::app_view) fn prompt_export_industrial_points(
        &mut self,
        format: PointTableFormat,
        cx: &mut Context<Self>,
    ) {
        self.prompt_export_industrial_points_with_scope(format, false, cx);
    }

    pub(in crate::gui::views::app_view) fn prompt_export_selected_industrial_points(
        &mut self,
        format: PointTableFormat,
        cx: &mut Context<Self>,
    ) {
        self.prompt_export_industrial_points_with_scope(format, true, cx);
    }

    pub(in crate::gui::views::app_view) fn prompt_export_industrial_point_template(
        &mut self,
        format: PointTableFormat,
        cx: &mut Context<Self>,
    ) {
        if self.modbus_transport_locked(true) {
            self.set_local_error_message(
                "Stop the industrial simulator before exporting its template",
                cx,
            );
            return;
        }
        let mode = self.local_services.active_industrial_kind;
        let template = new_simulator_point(mode, 0);
        let content = match definition_exchange::encode(format, mode.key(), &[template]) {
            Ok(content) => content,
            Err(error) => {
                self.set_local_error_message(error, cx);
                return;
            }
        };
        self.prompt_export_point_table_content(
            format,
            content,
            format!("rustman-{}-point-template", mode.key()),
            "Exported protocol template",
            cx,
        );
    }

    pub(in crate::gui::views::app_view) fn prompt_export_industrial_points_with_scope(
        &mut self,
        format: PointTableFormat,
        selected_only: bool,
        cx: &mut Context<Self>,
    ) {
        if self.modbus_transport_locked(true) {
            self.set_local_error_message(
                "Stop the industrial simulator before exporting its data model",
                cx,
            );
            return;
        }
        let mode = self.local_services.active_industrial_kind;
        let points = self
            .local_services
            .industrial_points
            .get(&mode)
            .map(|points| {
                industrial_point_rows_for_export(
                    points,
                    &self.local_services.selected_industrial_points,
                    selected_only,
                )
            })
            .unwrap_or_default();
        if selected_only && points.is_empty() {
            self.set_local_error_message("Select at least one point to export", cx);
            return;
        }
        let content = match definition_exchange::encode(format, mode.key(), &points) {
            Ok(content) => content,
            Err(error) => {
                self.set_local_error_message(error, cx);
                return;
            }
        };
        let suffix = if selected_only { "selected-points" } else { "points" };
        let description = if selected_only {
            "Exported selected point definitions"
        } else {
            "Exported point definitions"
        };
        self.prompt_export_point_table_content(
            format,
            content,
            format!("rustman-{}-{suffix}", mode.key()),
            description,
            cx,
        );
    }

    pub(in crate::gui::views::app_view) fn prompt_export_point_table_content(
        &mut self,
        format: PointTableFormat,
        content: Vec<u8>,
        suggested_stem: String,
        success_prefix: &'static str,
        cx: &mut Context<Self>,
    ) {
        let suggested_name = format!("{suggested_stem}.{}", format.extension());
        let picker = cx.prompt_for_new_path(&default_dialog_directory(), Some(&suggested_name));
        cx.spawn(async move |this, cx| {
            let path = match picker.await {
                Ok(Ok(Some(path))) => path,
                Ok(Ok(None)) => {
                    let _ = this.update(cx, |this, cx| {
                        this.set_local_toast_message("Point table export canceled", cx);
                    });
                    return;
                }
                Ok(Err(error)) => {
                    let _ = this.update(cx, |this, cx| {
                        this.set_local_error_message(
                            format!("Could not open point table export dialog: {error}"),
                            cx,
                        );
                    });
                    return;
                }
                Err(error) => {
                    let _ = this.update(cx, |this, cx| {
                        this.set_local_error_message(
                            format!("Point table export dialog canceled unexpectedly: {error}"),
                            cx,
                        );
                    });
                    return;
                }
            };
            let write_path = path.clone();
            let write_result = cx
                .background_executor()
                .spawn(async move { std::fs::write(write_path, content) })
                .await;
            let _ = this.update(cx, |this, cx| match write_result {
                Ok(()) => this.set_local_toast_message(format!(
                    "{success_prefix} ({}): {}",
                    format.label(),
                    path.display()
                ), cx),
                Err(error) => this.set_local_error_message(
                    format!("Could not export point table: {error}"),
                    cx,
                ),
            });
        })
        .detach();
    }

    pub(in crate::gui::views::app_view) fn prompt_import_industrial_points(&mut self, cx: &mut Context<Self>) {
        let scope = self.industrial_point_scope(cx);
        if let Err(error) = self.check_service_point_action_scope(&scope, cx) {
            self.set_local_error_message(error, cx);
            return;
        }
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Import point table (.csv or .json)".into()),
        });
        cx.spawn(async move |this, cx| {
            let path = match picker.await {
                Ok(Ok(Some(paths))) => match paths.into_iter().next() {
                    Some(path) => path,
                    None => return,
                },
                Ok(Ok(None)) => {
                    let _ = this.update(cx, |this, cx| {
                        this.set_local_toast_message("Point table import canceled", cx);
                    });
                    return;
                }
                Ok(Err(error)) => {
                    let _ = this.update(cx, |this, cx| {
                        this.set_local_error_message(
                            format!("Could not open point table import dialog: {error}"),
                            cx,
                        );
                    });
                    return;
                }
                Err(error) => {
                    let _ = this.update(cx, |this, cx| {
                        this.set_local_error_message(
                            format!("Point table import dialog canceled unexpectedly: {error}"),
                            cx,
                        );
                    });
                    return;
                }
            };
            let current = this.update(cx, |this, cx| {
                if let Err(error) = this.check_service_point_action_scope(&scope, cx) {
                    this.set_local_error_message(error, cx);
                    return false;
                }
                true
            }).unwrap_or(false);
            if !current { return; }
            let read_path = path.clone();
            let decoded = cx
                .background_executor()
                .spawn(async move {
                    let bytes = definition_exchange::read_bounded(&read_path)?;
                    definition_exchange::decode(&read_path, &bytes)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if let Err(error) = this.check_service_point_action_scope(&scope, cx) {
                    this.set_local_error_message(error, cx);
                    return;
                }
                let (protocol, points) = match decoded {
                    Ok(value) => value,
                    Err(error) => {
                        this.set_local_error_message(error, cx);
                        return;
                    }
                };
                let mode = this.local_services.active_industrial_kind;
                if protocol != mode.key() {
                    this.set_local_error_message(
                        format!(
                            "The point table is for {}, not {}",
                            if protocol.is_empty() { "an unknown protocol" } else { &protocol },
                            mode.label()
                        ),
                        cx,
                    );
                    return;
                }
                if let Err(error) = this.validate_imported_industrial_points(mode, &points, cx) {
                    this.set_local_error_message(error, cx);
                    return;
                }
                let mut preview = imported_point_table_preview(mode, &points);
                preview.push_str(&definition_exchange::duplicate_target_warning(&scope.profile.points, &points));
                let import_path = path.clone();
                let points_for_dialog = points.clone();
                let view = cx.entity().clone();
                this.open_deferred_confirmation(cx, move |dialog, window, _| {
                    let layout = ui_layout::DialogLayout::new(window.viewport_size(), px(620.));
                    let scope = scope.clone();
                    let confirm_view = view.clone();
                    let preview = preview.clone();
                    let points = points_for_dialog.clone();
                    let import_path = import_path.clone();
                    layout.frame(dialog)
                        .title(Label::new(tr("Review point table import")))
                        .child(layout.scrolling_form(px(320.)).child(Label::new(preview).whitespace_normal()))
                        .confirm()
                        .button_props(
                            DialogButtonProps::default()
                                .show_cancel(true)
                                .ok_text(tr("Import points"))
                                .cancel_text(tr("Cancel")),
                        )
                        .on_ok(move |_, _, cx| {
                            let points = points.clone();
                            let import_path = import_path.clone();
                            confirm_view.update(cx, |this, cx| {
                                if let Err(error) = this.check_service_point_action_scope(&scope, cx) {
                                    this.set_local_error_message(error, cx);
                                    return false;
                                }
                                if let Err(error) = this.append_imported_industrial_points(
                                    mode, points, cx,
                                ) {
                                    this.set_local_error_message(error, cx);
                                    return false;
                                }
                                this.set_local_toast_message(
                                    format!(
                                        "Imported point definitions from {}",
                                        import_path.display()
                                    ),
                                    cx,
                                );
                                true
                            })
                        })
                });
            });
        })
        .detach();
    }

    pub(in crate::gui::views::app_view) fn validate_imported_industrial_points(
        &self, mode: IndustrialMode, imported: &[IndustrialSimulatorPointDraft], cx: &Context<Self>,
    ) -> Result<(), String> {
        let scope = self.industrial_point_scope(cx);
        let points = definitions::imported(&scope.profile.points, imported, mode.key())?;
        self.preflight_industrial_points(&scope, &points, cx)
    }

    pub(in crate::gui::views::app_view) fn append_imported_industrial_points(
        &mut self, mode: IndustrialMode, imported: Vec<IndustrialSimulatorPointDraft>, cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let scope = self.industrial_point_scope(cx);
        let points = definitions::imported(&scope.profile.points, &imported, mode.key())?;
        self.admit_industrial_points(&scope, points, cx)?;
        self.local_services.selected_industrial_point = None;
        self.local_services.selected_industrial_points.clear();
        self.sync_industrial_simulator_table(cx);
        self.local_services
            .industrial_points_table
            .update(cx, |table, cx| table.clear_selection(cx));
        self.store_industrial_profile_editor(mode, cx);
        self.schedule_gui_session_save(cx);
        Ok(())
    }

    pub(in crate::gui::views::app_view) fn toggle_industrial_simulator_point_enabled(
        &mut self,
        enabled: bool,
        cx: &mut Context<Self>,
    ) {
        self.local_services.industrial_point_enabled = enabled;
        cx.notify();
    }

    pub(in crate::gui::views::app_view) fn clear_industrial_simulator_point_editor(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.local_services.simulation.load_rule(&rustman_iot_api::simulation::SimulationRule::Static, window, cx);
        for input in [
            &self.local_services.industrial_point_device_input,
            &self.local_services.industrial_point_name_input,
            &self.local_services.industrial_point_target_input,
            &self.local_services.industrial_point_type_input,
            &self.local_services.industrial_point_value_input,
        ] {
            input.update(cx, |input, cx| input.set_value("", window, cx));
        }
    }

    pub(in crate::gui::views::app_view) fn sync_industrial_simulator_table(&mut self, cx: &mut Context<Self>) {
        let rows = self
            .local_services
            .industrial_points
            .get(&self.local_services.active_industrial_kind)
            .cloned()
            .unwrap_or_default();
        self.local_services
            .industrial_points_table
            .update(cx, |table, cx| {
                table.delegate_mut().set_selection(self.local_services.selected_industrial_points.clone());
                table.delegate_mut().set_rows(rows, self.local_services.active_industrial_kind.supports_simulation());
                table.delegate_mut().set_view(industrial::table::IndustrialTableView::Definitions);
                table.clear_selection(cx);
                table.refresh(cx);
            });
    }

    pub(in crate::gui::views::app_view) fn industrial_simulator_data(
        &self,
        mode: IndustrialMode,
        cx: &Context<Self>,
    ) -> Result<(Vec<SimulatorDevice>, Vec<SimulatorDataPoint>), String> {
        let drafts = self
            .local_services
            .industrial_points
            .get(&mode)
            .cloned()
            .unwrap_or_default();
        let mut devices = std::collections::BTreeMap::new();
        let mut points = Vec::new();
        for draft in drafts.into_iter().filter(|draft| draft.enabled) {
            let value = parse_simulator_point_value(&draft.data_type, &draft.value)?;
            let mut point = SimulatorDataPoint::new(
                draft.id,
                draft.device_id.clone(),
                draft.name,
                draft.target,
                draft.data_type,
                value,
                if draft.writable {
                    SimulatorPointAccess::ReadWrite
                } else {
                    SimulatorPointAccess::ReadOnly
                },
            );
            point.simulation = draft.simulation;
            if mode == IndustrialMode::OmronFins {
                point.options.insert(
                    "word_order".into(),
                    DataValue::Text(
                        self.industrial
                            .fins_simulator_word_order_select
                            .read(cx)
                            .selected_value()
                            .copied()
                            .unwrap_or("CDAB")
                            .to_string(),
                    ),
                );
            }
            let mut device = SimulatorDevice::new(
                draft.device_id.clone(),
                format!("{} {}", mode.label(), draft.device_id),
            );
            if mode == IndustrialMode::Modbus {
                let unit_id = draft.device_id.parse::<u8>().map_err(|_| {
                    format!(
                        "Modbus simulator device '{}' must be a unit id from 1 to 255",
                        draft.device_id
                    )
                })?;
                if unit_id == 0 {
                    return Err(
                        "Modbus simulator unit id 0 is reserved for broadcast requests".into(),
                    );
                }
                device
                    .options
                    .insert("unit_id".into(), DataValue::Unsigned(u64::from(unit_id)));
            }
            devices.entry(draft.device_id).or_insert(device);
            points.push(point);
        }
        if points.is_empty() {
            return Err(format!(
                "Enable at least one {} simulator data point",
                mode.label()
            ));
        }
        Ok((devices.into_values().collect(), points))
    }
}
