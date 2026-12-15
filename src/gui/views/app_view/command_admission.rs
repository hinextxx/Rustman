use super::*;
use gpui_kit::component::{dialog::DialogButtonProps, WindowExt as _};

pub(super) fn defer_window_operation(
    handle: AnyWindowHandle,
    cx: &mut App,
    action: impl FnOnce(&mut Window, &mut App) + 'static,
) {
    cx.defer(move |cx| {
        let _ = cx.update_window(handle, move |_, window, cx| action(window, cx));
    });
}

impl RustmanAppView {
    pub(super) fn open_deferred_dialog(
        &self,
        cx: &mut Context<Self>,
        build: impl Fn(
                gpui_kit::component::dialog::Dialog,
                &mut Window,
                &mut App,
            ) -> gpui_kit::component::dialog::Dialog
            + 'static,
    ) {
        self.open_deferred_dialog_with_focus(None, cx, build);
    }

    pub(super) fn open_deferred_dialog_with_focus(
        &self,
        initial_focus: Option<FocusHandle>,
        cx: &mut Context<Self>,
        build: impl Fn(
                gpui_kit::component::dialog::Dialog,
                &mut Window,
                &mut App,
            ) -> gpui_kit::component::dialog::Dialog
            + 'static,
    ) {
        self.defer_dialog_open(initial_focus, cx, move |window, cx| {
            window.open_dialog(cx, build);
        });
    }

    pub(super) fn open_deferred_confirmation(
        &self,
        cx: &mut Context<Self>,
        build: impl Fn(
                gpui_kit::component::dialog::AlertDialog,
                &mut Window,
                &mut App,
            ) -> gpui_kit::component::dialog::AlertDialog
            + 'static,
    ) {
        self.open_deferred_confirmation_with_focus(None, cx, build);
    }

    pub(super) fn open_deferred_confirmation_with_focus(
        &self,
        initial_focus: Option<FocusHandle>,
        cx: &mut Context<Self>,
        build: impl Fn(
                gpui_kit::component::dialog::AlertDialog,
                &mut Window,
                &mut App,
            ) -> gpui_kit::component::dialog::AlertDialog
            + 'static,
    ) {
        self.defer_dialog_open(initial_focus, cx, move |window, cx| {
            window.open_alert_dialog(cx, build);
        });
    }

    pub(super) fn defer_dialog_open(
        &self,
        initial_focus: Option<FocusHandle>,
        cx: &mut Context<Self>,
        open: impl FnOnce(&mut Window, &mut App) + 'static,
    ) {
        // Action callbacks borrow the window. Open only after that borrow is released.
        let handle = self.window_handle;
        let focus = self.focus_handle.clone();
        defer_window_operation(handle, cx, move |window, cx| {
                // A dismissed menu must not become Dialog's saved return target.
                // Keep valid input/nested-dialog focus; Root owns restoration on close.
                if dialog_needs_workspace_focus(
                    window.has_active_dialog(cx),
                    focus.contains_focused(window, cx),
                ) {
                    focus.focus(window, cx);
                }
                open(window, cx);
                if let Some(initial_focus) = initial_focus {
                    initial_focus.focus(window, cx);
                }
        });
    }

    pub(super) fn recover_command_admission(
        &mut self,
        intents: Vec<GuiIntent>,
        message: &str,
        cx: &mut Context<Self>,
    ) {
        // Retain one rejected batch in a modal, not an unbounded retry task/queue.
        // Snapshot hydration pauses so rejected editor values cannot be overwritten.
        self.command_admission_blocked = true;
        self.set_local_error_message(message, cx);
        let view = cx.entity();
        self.open_deferred_confirmation(cx, move |dialog, _, _| {
                #[cfg(feature = "acceptance")]
                let dialog = {
                    let release = view.clone();
                    dialog.child(Button::new("acceptance-release-recovery")
                        .label("Release acceptance faults")
                        .on_click(move |_, _, cx| release.update(cx, |this, cx| {
                            this.tx.acceptance_release();
                            this.set_local_toast_message("Acceptance faults released; retry or discard the change", cx);
                        })))
                };
                let retry_view = view.clone();
                let discard_view = view.clone();
                let cancel_view = view.clone();
                let intents = intents.clone();
                dialog
                    .title(tr("Backend command not queued"))
                    .child("Your change is retained here. Retry when the backend catches up, then repeat the original Save or Send action if needed. Discard explicitly abandons this change.")
                    .child(Button::new("admission-cancel-http")
                        .label(tr("Stop active work"))
                        .on_click(move |_, _, cx| {
                            cancel_view.update(cx, |this, cx| this.stop_active_work(cx));
                        }))
                    .confirm()
                    .close_button(false)
                    .keyboard(false)
                    .button_props(DialogButtonProps::default().show_cancel(true)
                        .ok_text(tr("Retry change"))
                        .cancel_text(tr("Discard change")))
                    .on_ok(move |_, _, cx| {
                        retry_view.update(cx, |this, cx| {
                            match this.tx.send_batch(intents.clone()) {
                                Ok(()) => {
                                    this.command_admission_blocked = false;
                                    this.clear_local_status_error(cx);
                                    this.set_local_toast_message("Change queued. Repeat the original action if needed.", cx);
                                    true
                                }
                                Err(error) => {
                                    this.set_local_error_message(error.message(), cx);
                                    false
                                }
                            }
                        })
                    })
                    .on_cancel(move |_, _, cx| {
                        let hydrate_view = discard_view.clone();
                        discard_view.update(cx, |this, cx| {
                            this.command_admission_blocked = false;
                            this.clear_local_status_error(cx);
                        });
                        cx.defer(move |cx| hydrate_view.update(cx, |this, cx| this.apply_snapshot(cx)));
                        true
                    })
        });
    }

    pub(super) fn cancel_active_http_request(&mut self, cx: &mut Context<Self>) {
        let message = if self.tx.cancel_http(&self.rest.active_request_id) {
            "Canceling request..."
        } else {
            "No running HTTP request to cancel"
        };
        self.set_local_toast_message(message, cx);
    }

    #[cfg(feature = "acceptance")]
    pub(super) fn acceptance_controls(&self, cx: &Context<Self>) -> AnyElement {
        use gpui_kit::base::ScrollbarHandle as _;
        use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
        let report = cx.entity();
        h_flex().gap_2()
            .child(Button::new("acceptance-measure").small().label("Measure")
                .tooltip("Acceptance only: measure 30 post-render frames per module without sending requests")
                .on_click(cx.listener(|this,_,window,cx| this.measure_native_frames(window,cx))))
            .child(Button::new("acceptance-fill-queue").small().label("Fill queue")
                .tooltip("Acceptance only: reserve real command capacity for up to 60 seconds")
                .on_click(cx.listener(|this, _, _, cx| {
                    let count = this.tx.acceptance_fill_admission();
                    this.set_local_toast_message(format!("Acceptance: {count} command slots reserved"), cx);
                    cx.spawn(async move |this, cx| {
                        cx.background_executor().timer(Duration::from_secs(60)).await;
                        let _ = this.update(cx, |this, _| this.tx.acceptance_release());
                    }).detach();
                })))
            .child(Button::new("acceptance-delay-save").small().label("Delay Save")
                .tooltip("Acceptance only: delay the next explicit save before storage for up to 30 seconds")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.tx.acceptance_delay_save();
                    this.set_local_toast_message("Acceptance: next explicit Save is delayed until release or timeout", cx);
                })))
            .child(Button::new("acceptance-release").small().label("Release")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.tx.acceptance_release();
                    this.set_local_toast_message("Acceptance faults released", cx);
                })))
            .child(Button::new("acceptance-viewport").small().label("Viewport")
                .dropdown_menu_with_anchor(Anchor::TopLeft, workspace_menu(self.focus_handle.clone(), move |mut menu, _, _| {
                    for (width, height) in [(1120., 720.), (1152., 768.), (1440., 900.)] {
                        menu = menu.item(PopupMenuItem::new(format!("{width:.0} x {height:.0}"))
                            .on_click(move |_, window, _| window.resize(size(px(width), px(height)))));
                    }
                    let table_report = report.clone();
                    menu = menu.separator().item(PopupMenuItem::new("Report industrial table viewport")
                        .on_click(move |_, _, cx| {
                            table_report.update(cx, |this, cx| {
                                let table = this.local_services.industrial_points_table.read(cx);
                                let handle = &table.horizontal_scroll_handle;
                                let message = format!("Table viewport: {:?}; content: {:?}; offset: {:?}", handle.bounds(), handle.content_size(), handle.offset());
                                this.set_local_toast_message(message, cx);
                            });
                        }));
                    let table_scroll = report.clone();
                    menu = menu.item(PopupMenuItem::new("Reveal industrial live columns")
                        .on_click(move |_, _, cx| {
                            table_scroll.update(cx, |this, cx| {
                                this.local_services.industrial_points_table.update(cx, |table, cx| table.scroll_to_col(6, cx));
                            });
                        }));
                    let report = report.clone();
                    menu.separator().item(PopupMenuItem::new("Report actual viewport")
                        .on_click(move |_, window, cx| {
                            let viewport = window.viewport_size();
                            report.update(cx, |this, cx| this.set_local_toast_message(
                                format!("Native viewport: {:.0} x {:.0} logical pixels", f32::from(viewport.width), f32::from(viewport.height)), cx));
                        }))
                })))
            .into_any_element()
    }

    fn stop_active_work(&mut self, cx: &mut Context<Self>) {
        if self.runner.as_ref().is_some_and(|r| r.running.is_some()) { self.stop_runner(cx); return; }
        if self.active_module == AppModule::Rest {
            self.cancel_active_http_request(cx);
            return;
        }
        if self.active_module == AppModule::Realtime && self.realtime.mode == RealtimeMode::WebSocket {
            let message = if self.tx.disconnect_websocket(&self.rest.active_request_id) {
                "Disconnecting WebSocket..."
            } else { "No active WebSocket connection to stop" };
            self.set_local_toast_message(message, cx);
            return;
        }
        if self.active_module == AppModule::Graphql {
            if self.graphql.is_operation_pending {
                match self.protocol.sessions.cancel_current_execution(&self.protocol.graphql_session_id) {
                    Ok(()) => self.set_local_toast_message("Canceling GraphQL operation...", cx),
                    Err(error) => self.set_local_error_message(error.user_message(), cx),
                }
                return;
            }
            if can_stop_connection(self.graphql.connection_state) {
                self.toggle_graphql_connected(cx);
                return;
            }
        }
        if self.active_module == AppModule::Realtime {
            match self.realtime.mode {
                RealtimeMode::Sse if can_stop_connection(self.realtime.sse.connection_state) => {
                    self.toggle_sse_connected(cx); return;
                }
                RealtimeMode::SocketIo if can_stop_connection(self.realtime.socketio.connection_state) => {
                    self.toggle_socketio_connected(cx); return;
                }
                RealtimeMode::Mqtt if can_stop_connection(self.realtime.mqtt.connection_state) => {
                    self.toggle_mqtt_connected(cx); return;
                }
                RealtimeMode::Tcp | RealtimeMode::Udp => {
                    let udp = self.realtime.mode == RealtimeMode::Udp;
                    if can_stop_connection(self.socket_state(udp).state) {
                        self.toggle_socket(udp, cx); return;
                    }
                }
                _ => {}
            }
        }
        self.set_local_toast_message("No active work to stop in this workspace", cx);
    }
}

fn dialog_needs_workspace_focus(has_dialog: bool, workspace_contains_focus: bool) -> bool {
    !has_dialog && !workspace_contains_focus
}

fn can_stop_connection(state: ConnectionState) -> bool {
    matches!(state, ConnectionState::Connecting | ConnectionState::Connected | ConnectionState::Reconnecting)
}
