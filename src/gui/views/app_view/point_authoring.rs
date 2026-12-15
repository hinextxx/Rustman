use super::*;
use super::point_lists::{PointNavigation, PointAuthoringScope};
use gpui_kit::component::{dialog::{DialogFooter, DialogClose}, WindowExt as _};

impl RustmanAppView {
    pub(super) fn has_unfinished_point_cell(&self, cx: &App) -> bool {
        self.industrial.points.read(cx).has_cell_edit(cx)
            || self.industrial.snmp_service.read(cx).editing(cx)
            || self.industrial.snmp_sender.read(cx).editing(cx)
            || self.industrial.monitor.read(cx).has_cell_edit()
            || self.local_services.industrial_points_table.read(cx).delegate().editing.is_some()
    }

    pub(super) fn ensure_point_cells_finished(&mut self, cx: &mut Context<Self>) -> bool {
        if let Err(error) = self.industrial.snmp_sender.read(cx).capture(cx) {
            self.set_local_error_message(format!("Correct the SNMP sender definition before leaving: {error}"), cx);
            return false;
        }
        if let Err(error) = self.industrial.snmp_receiver.read(cx).capture(cx) {
            self.set_local_error_message(format!("Correct the SNMP receiver definition before leaving: {error}"), cx);
            return false;
        }
        if let Err(error) = self.industrial.snmp_service.read(cx).validate_draft(cx) {
            self.set_local_error_message(format!("Correct the SNMP service definition before leaving: {error}"), cx);
            return false;
        }
        if self.has_unfinished_point_cell(cx) {
            self.set_local_error_message("Submit or cancel the current point cell first; no action was sent", cx);
            return false;
        }
        true
    }

    pub(super) fn request_point_navigation(&mut self, action: PointNavigation, cx: &mut Context<Self>) {
        if !self.ensure_point_cells_finished(cx) { return; }
        let parent = cx.entity();
        let handle = self.window_handle;
        cx.defer(move |cx| {
            let _ = cx.update_window(handle, move |_, window, cx| parent.update(cx, |this, cx| {
                if !this.ensure_point_cells_finished(cx) { return; }
                if this.workspaces.frozen || this.workspaces.recovery || this.industrial.operation_pending {
                    this.set_local_error_message("Finish pending workspace and client operations first", cx); return;
                }
                let scope = match this.industrial.points.read(cx).authoring_scope(cx) {
                    Ok(scope) => scope,
                    Err(error) => { this.set_local_error_message(error, cx); return; }
                };
                if !this.industrial.points.read(cx).has_unapplied_edits(cx) {
                    this.finish_point_navigation(&action, false, window, cx); return;
                }
                let workspace = this.workspaces.identity();
                let parent = cx.entity();
                this.open_deferred_dialog(cx, move |dialog, window, _| {
                    let layout = ui_layout::DialogLayout::new(window.viewport_size(), px(540.));
                    let buttons = [("Discard", false), ("Apply", true)].into_iter().map(|(label, apply)| {
                        let parent = parent.clone(); let workspace = workspace.clone();
                        let scope = scope.clone(); let action = action.clone();
                        Button::new(label).label(tr(label)).when(apply, |b| b.primary())
                            .on_click(move |_, window, cx| {
                                let accepted = parent.update(cx, |this, cx| {
                                    if this.workspaces.identity() != workspace || !this.point_authoring_matches(&scope, cx) {
                                        this.set_local_error_message("Workspace or point editor changed; reopen the action", cx); return false;
                                    }
                                    this.finish_point_navigation(&action, apply, window, cx)
                                });
                                if accepted { window.close_dialog(cx); }
                            })
                    });
                    layout.frame(dialog).title(tr("Unapplied point edits"))
                        .child("Apply changes to local definitions, discard the form changes, or cancel navigation. Apply does not send or write to a device. Save explicitly afterward.")
                        .footer(DialogFooter::new()
                            .child(DialogClose::new().child(Button::new("point-navigation-cancel").label(tr("Cancel"))))
                            .children(buttons))
                });
            }));
        });
    }

    fn point_authoring_matches(&self, expected: &PointAuthoringScope, cx: &App) -> bool {
        !self.workspaces.frozen && !self.workspaces.recovery && !self.industrial.operation_pending
            && self.industrial.points.read(cx).authoring_scope(cx).as_ref() == Ok(expected)
    }

    fn finish_point_navigation(&mut self, action: &PointNavigation, apply: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let target_protocol = match action {
            PointNavigation::OpenList(id) | PointNavigation::OpenPoint(id, _) => {
                let Some(list) = self.industrial.points.read(cx).drafts().into_iter().find(|l| &l.id == id) else {
                    self.set_local_error_message("Point list no longer exists", cx); return false;
                };
                Some(list.protocol)
            }
            PointNavigation::OpenMonitor(name) => {
                if !self.industrial.monitor.read(cx).drafts().iter().any(|d| &d.config.name == name) {
                    self.set_local_error_message("Monitoring group no longer exists", cx); return false;
                }
                Some(rustman_iot_api::ProtocolId::OpcUa)
            }
            _ => None,
        };
        if target_protocol.as_ref().is_some_and(|target| self.industrial.connected_protocol.as_ref().is_some_and(|connected| connected != target)) {
            self.set_local_error_message("Disconnect the current industrial client before opening another protocol", cx); return false;
        }
        if matches!(action, PointNavigation::Transport(_)) && self.modbus_transport_locked(false) {
            self.set_local_error_message("Disconnect before changing transport", cx); return false;
        }
        if target_protocol.is_some() && self.active_module == AppModule::Grpc {
            if let Err(error) = self.grpc.update(cx, |view, cx| view.flush(cx)) {
                self.set_local_error_message(error, cx); return false;
            }
        }
        if let Err(error) = self.industrial.points.update(cx, |view, cx| view.navigate(action, apply, window, cx)) {
            self.set_local_error_message(error, cx); return false;
        }
        match action {
            PointNavigation::Protocol(mode) => self.set_industrial_mode_now(*mode, cx),
            PointNavigation::Transport(transport) => self.set_modbus_transport_now(false, *transport, cx),
            _ => {}
        }
        if let Some(protocol) = target_protocol {
            let mode = if protocol == rustman_iot_api::ProtocolId::ModbusRtu { IndustrialMode::Modbus }
                else { IndustrialMode::ALL.into_iter().find(|mode| industrial::industrial_protocol_id(*mode) == protocol).unwrap_or(IndustrialMode::Modbus) };
            self.set_industrial_mode_now(mode, cx);
            if mode == IndustrialMode::Modbus {
                let transport = if protocol == rustman_iot_api::ProtocolId::ModbusRtu {
                    crate::gui::session::modbus::ModbusTransport::Rtu
                } else { crate::gui::session::modbus::ModbusTransport::Tcp };
                if self.modbus_is_rtu(false) != (transport == crate::gui::session::modbus::ModbusTransport::Rtu) {
                    self.set_modbus_transport_now(false, transport, cx);
                }
            }
            self.set_module(AppModule::Industrial, cx);
            self.industrial.points_visible = true;
            if let PointNavigation::OpenMonitor(name) = action {
                self.industrial.monitor.update(cx, |view, cx| view.open_named_group(name, window, cx));
            }
        }
        cx.notify(); true
    }
}
