use super::*;
use crate::gui::workspaces::{WorkspaceCommand, WorkspacePreview, WorkspaceUpdate};
use gpui_kit::component::{
    dialog::DialogButtonProps, input::Input, label::Label, Disableable as _, StyledExt as _,
};
use std::path::PathBuf;

#[derive(Default)]
pub(super) struct WorkspaceViewState {
    pub(super) frozen: bool,
    pub(super) restart: bool,
    pub(super) failure: Option<String>,
    busy: bool,
    installation: Option<PathBuf>,
    next_launch: Option<PathBuf>,
    pending: Option<WorkspacePreview>,
    active: Option<crate::gui::workspaces::ActiveWorkspace>,
    pub(super) recovery: bool,
}

impl WorkspaceViewState {
    pub(super) fn identity(&self) -> Option<(rustman_application::domain::WorkspaceId, PathBuf)> {
        self.active.as_ref().map(|active| (active.id, active.directory.clone()))
    }

    pub(super) fn ready_for_update(&self) -> bool {
        !self.busy && !self.frozen && self.pending.is_none() && self.active.is_some()
    }
}

impl RustmanAppView {
    pub(super) fn render_workspace_recovery(&self, cx: &Context<Self>) -> impl IntoElement {
        v_flex().flex_1().h_full().min_h_0().min_w_0()
            .child(self.render_app_header(cx))
            .child(v_flex().flex_1().min_h_0().p_6().overflow_y_scrollbar()
                .child(v_flex().w_full().max_w(px(820.)).mx_auto().gap_4()
                    .child(Label::new(tr("Workspace recovery required")).text_xl().font_semibold())
                    .child(self.render_workspace_actions(cx))))
    }

    pub(super) fn render_workspace_actions(&self, cx: &Context<Self>) -> impl IntoElement {
        let blocked = self.workspaces.busy || self.workspaces.pending.is_some();
        v_flex().w_full().min_w_0().gap_2()
            .child(Label::new(tr("Local workspaces")).font_semibold())
            .when_some(self.workspaces.active.as_ref(), |this, active| this
                .child(Label::new(format!("{}: {} ({})", tr("Active"), active.name, active.id)).whitespace_normal().text_sm())
                .child(workspace_path("Active directory", &active.directory)))
            .when(self.workspaces.recovery, |this| this.child(Label::new(tr("No workspace is active. Choose a valid directory to recover; no fallback was opened.")).whitespace_normal().text_sm()))
            .child(Label::new(tr(if crate::gui::relaunch::available(cx) {
                "Switch workspaces with saved drafts and acknowledged shutdown. Rustman reopens; requests and services stay stopped."
            } else {
                "Switch workspaces with saved drafts and acknowledged shutdown. Rustman exits; reopen it to use the selected directory."
            })).whitespace_normal().text_sm())
            .when_some(self.workspaces.installation.as_ref(), |this, path| this.child(workspace_path("Installation", path)))
            .when_some(self.workspaces.next_launch.as_ref(), |this, path| this.child(workspace_path("Next launch", path)))
            .child(h_flex().gap_2().flex_wrap()
                .child(Button::new("workspace-create").icon(IconName::Plus).label(tr("New workspace")).disabled(blocked)
                    .tooltip(tr("Create an empty private subdirectory without replacing existing data"))
                    .on_click(cx.listener(|this, _, window, cx| this.prompt_workspace_name(window, cx))))
                .child(Button::new("workspace-open").icon(IconName::Folder).label(tr("Open workspace")).disabled(blocked)
                    .tooltip(tr("Inspect an existing native directory without repair or migration"))
                    .on_click(cx.listener(|this, _, _, cx| this.prompt_workspace_directory(None, cx))))
                .when(self.workspaces.pending.is_some(), |this| this.child(Button::new("workspace-review").label(tr("Review pending choice")).disabled(self.workspaces.busy)
                    .on_click(cx.listener(|this, _, _, cx| { if let Some(preview) = this.workspaces.pending.clone() { this.show_workspace_preview(preview, cx); } }))))
                .child(Button::new("workspace-info").label(tr("Refresh status")).disabled(self.workspaces.busy)
                    .on_click(cx.listener(|this, _, _, cx| { this.queue_workspace_command(WorkspaceCommand::Info, cx); }))))
            .when(self.workspaces.busy, |this| this.child(Label::new(tr("Checking workspace...")).text_sm()))
    }

    fn queue_workspace_command(
        &mut self,
        mut command: WorkspaceCommand,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.workspaces.busy {
            return false;
        }
        if matches!(&command, WorkspaceCommand::Select { .. } | WorkspaceCommand::Resolve { .. })
            && self.environment_editor_blocks_shutdown(cx)
        {
            return false;
        }
        if matches!(&command, WorkspaceCommand::Select { .. } | WorkspaceCommand::Resolve { .. })
            && self.has_unsaved_scenario(cx)
        {
            self.set_local_error_message("Save or discard the Runner scenario before switching workspaces", cx);
            return false;
        }
        if matches!(&command, WorkspaceCommand::Select { .. } | WorkspaceCommand::Resolve { .. })
            && !self.ensure_point_cells_finished(cx)
        {
            return false;
        }
        if self.command_admission_blocked {
            self.set_local_error_message(
                "Resolve the unqueued editor change before choosing another workspace",
                cx,
            );
            return false;
        }
        let mut intents = Vec::new();
        if !self.workspaces.recovery {
            if let WorkspaceCommand::Select { generation, .. } = &mut command {
                let Some(save) = self.prepare_restart_session(false, cx) else { return false; };
                *generation = self.session_save_generation;
                intents.push(save);
            }
        }
        intents.push(GuiIntent::Workspace(command));
        let transition = intents.iter().any(|intent| {
            matches!(
                intent,
                GuiIntent::Workspace(
                    WorkspaceCommand::Select { .. } | WorkspaceCommand::Resolve { .. }
                )
            )
        });
        match self.tx.send_batch(intents) {
            Ok(()) => {
                self.workspaces.frozen = transition;
                self.workspaces.busy = true;
                self.local_status_error = None;
                cx.notify();
                true
            }
            Err(error) => {
                self.set_local_error_message(error.message(), cx);
                false
            }
        }
    }

    pub(super) fn prepare_restart_session(
        &mut self,
        acknowledge: bool,
        cx: &mut Context<Self>,
    ) -> Option<GuiIntent> {
        if !self.queue_websocket_payload(true, cx) { return None; }
        let flushed = self.grpc.update(cx, |view, cx| view.flush(cx))
            .and_then(|_| self.nats.update(cx, |view, cx| view.flush(cx)))
            .and_then(|_| self.redis.update(cx, |view, cx| view.flush(cx)))
            .and_then(|_| self.coap.update(cx, |view, cx| view.flush(cx)))
            .and_then(|_| self.serial.update(cx, |view, cx| view.flush(cx)));
        if let Err(message) = flushed {
            self.set_local_error_message(message, cx);
            return None;
        }
        self.session_save_generation = self.session_save_generation.wrapping_add(1);
        Some(GuiIntent::SaveGuiSession {
            session: Box::new(self.gui_session_data(cx)),
            generation: self.session_save_generation,
            acknowledge,
        })
    }

    fn prompt_workspace_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = cx.new(|cx| InputState::new(window, cx).default_value("New workspace"));
        let initial_focus = name.read(cx).focus_handle(cx);
        let view = cx.entity();
        self.open_deferred_confirmation_with_focus(Some(initial_focus), cx, move |dialog, window, _| {
            let submit = view.clone();
            let name_for_submit = name.clone();
            let layout = ui_layout::DialogLayout::new(window.viewport_size(), px(560.));
            layout.frame(dialog).title(tr("New local workspace"))
                .child(layout.content().gap_3().child(Label::new(tr("Name"))).child(Input::new(&name).w_full())
                    .child(Label::new(tr("A new private directory will be created inside the parent you choose. Canceling selection keeps the created workspace on disk.")).whitespace_normal()))
                .confirm().button_props(DialogButtonProps::default().show_cancel(true).ok_text(tr("Choose parent")).cancel_text(tr("Cancel")))
                .on_ok(move |_, _, cx| {
                    let name = name_for_submit.read(cx).value().to_string();
                    submit.update(cx, |this, cx| {
                        if let Err(message) = rustman_application::domain::catalog::validate_name(&name) { this.set_local_error_message(message, cx); return false; }
                        this.prompt_workspace_directory(Some(name), cx);
                        true
                    })
                })
        });
    }

    fn prompt_workspace_directory(&mut self, create_name: Option<String>, cx: &mut Context<Self>) {
        self.workspaces.busy = true;
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(
                if create_name.is_some() {
                    "Choose parent for a new workspace"
                } else {
                    "Open native workspace directory"
                }
                .into(),
            ),
        });
        cx.spawn(async move |this, cx| {
            let result = picker.await;
            let _ = this.update(cx, |this, cx| {
                this.restore_workspace_focus(cx);
                this.workspaces.busy = false;
                match result {
                    Ok(Ok(Some(paths))) if !paths.is_empty() => {
                        let path = paths[0].clone();
                        let command = match create_name {
                            Some(name) => WorkspaceCommand::Create { parent: path, name },
                            None => WorkspaceCommand::Open { directory: path },
                        };
                        this.queue_workspace_command(command, cx);
                    }
                    Ok(Ok(_)) => this.set_local_toast_message(
                        "Workspace picker canceled; selection unchanged",
                        cx,
                    ),
                    _ => this.set_local_error_message("Could not select a workspace directory", cx),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn show_workspace_preview(&mut self, preview: WorkspacePreview, cx: &mut Context<Self>) {
        let view = cx.entity();
        self.open_deferred_confirmation(cx, move |dialog, window, cx| {
            let submit = view.clone();
            let cancel = view.clone();
            let id = preview.id;
            let uncertain = preview.uncertain;
            let layout = ui_layout::DialogLayout::new(window.viewport_size(), px(660.));
            layout.frame(dialog).title(if uncertain { "Resolve workspace selection" } else { "Switch local workspace?" })
                .child(layout.pane(px(235.)).overflow_y_scrollbar().child(layout.content().gap_3()
                    .child(Label::new(preview.directory.display().to_string()).whitespace_normal())
                    .child(Label::new(format!("{} collections / {} saved requests / {} recovery drafts / {} environments", preview.inspection.collections, preview.inspection.requests, preview.inspection.recovery_drafts, preview.inspection.environments)).whitespace_normal())
                    .child(Label::new(if preview.created { "The new empty workspace is ready on disk." } else { "Existing data passed read-only validation." }).whitespace_normal())
                    .child(Label::new(if uncertain { "The write acknowledgment was lost. Check the stored result; do not repeat the write or assume it was canceled." } else { crate::gui::relaunch::notice(cx) }).whitespace_normal())))
                .confirm().close_button(false).keyboard(false)
                .button_props(DialogButtonProps::default().show_cancel(true).ok_text(if uncertain { "Check saved selection" } else if crate::gui::relaunch::available(cx) { "Switch workspace" } else { "Close and switch" }).cancel_text(if uncertain { "Review later" } else { "Cancel" }))
                .on_ok(move |_, _, cx| submit.update(cx, |this, cx| this.queue_workspace_command(if uncertain { WorkspaceCommand::Resolve {id} } else { WorkspaceCommand::Select {id, generation: 0} }, cx)))
                .on_cancel(move |_, _, cx| { if uncertain { true } else { cancel.update(cx, |this, cx| this.queue_workspace_command(WorkspaceCommand::Cancel {id}, cx)) } })
        });
    }

    pub(super) fn apply_workspace_update(
        &mut self,
        update: WorkspaceUpdate,
        cx: &mut Context<Self>,
    ) {
        self.workspaces.busy = false;
        match update {
            WorkspaceUpdate::Info {
                active,
                installation,
                next_launch,
            } => {
                self.workspaces.recovery = active.is_none();
                self.workspaces.active = active;
                self.workspaces.installation = Some(installation);
                self.workspaces.next_launch = next_launch;
            }
            WorkspaceUpdate::Preview(preview) => {
                self.workspaces.pending = Some(preview.clone());
                self.show_workspace_preview(preview, cx);
            }
            WorkspaceUpdate::Selected { directory } => {
                self.workspaces.next_launch = Some(directory);
                self.workspaces.pending = None;
                self.begin_restart(cx);
            }
            WorkspaceUpdate::Canceled => {
                self.workspaces.pending = None;
                self.set_local_toast_message(
                    "Workspace selection canceled; no directory was deleted",
                    cx,
                );
            }
            WorkspaceUpdate::Failed { message, pending } => {
                self.workspaces.frozen = false;
                self.workspaces.pending = pending;
                self.set_local_error_message(message, cx);
            }
        }
        cx.notify();
    }

    pub(super) fn begin_restart(&mut self, cx: &mut Context<Self>) {
        self.software_update.cancel_download();
        self.workspaces.frozen = true;
        self.workspaces.restart = true;
        let grpc = self.grpc.update(cx, |view, cx| {
            view.cancel(cx);
            view.shutdown_service()
        });
        let coap = self.coap.update(cx, |view, cx| view.shutdown_service(cx));
        let nats = self.nats.update(cx, |view, cx| view.shutdown_service(cx));
        let redis = self.redis.update(cx, |view, cx| view.shutdown_service(cx));
        let network = self.protocol.sessions.clone();
        let industrial = self.industrial.runtime.clone();
        let dlt645 = self.industrial.dlt645_runtime.clone();
        let snmp = self.industrial.snmp_runtime.clone();
        let snmp_service = self.industrial.snmp_service_runtime.clone();
        let snmp_receiver = self.industrial.snmp_receiver_runtime.clone();
        let snmp_sender = self.industrial.snmp_sender_runtime.clone();
        let services = self.local_services.controller.clone();
        // Each owner drains independently; no full GUI/event queue may hold shutdown hostage.
        let drain = tokio::spawn(async move {
            let (network, industrial, services, grpc, (), dlt645, snmp, snmp_service, snmp_receiver, snmp_sender, nats, redis) = tokio::join!(
                network.shutdown(),
                industrial.shutdown(),
                services.shutdown(),
                grpc.shutdown(),
                coap.shutdown(),
                dlt645.shutdown(),
                snmp.shutdown(),
                snmp_service.shutdown(),
                snmp_receiver.shutdown(),
                snmp_sender.shutdown(),
                nats.shutdown(),
                redis.shutdown()
            );
            let failures = [
                nats.map_err(|e| e.to_string()),
                redis.map_err(|e| e.to_string()),
                network.map_err(|e| e.to_string()),
                industrial,
                dlt645,
                snmp,
                snmp_service,
                snmp_receiver,
                snmp_sender,
                services.map_err(|e| e.to_string()),
                grpc.map_err(|e| e.to_string()),
            ]
            .into_iter()
            .filter_map(Result::err)
            .collect::<Vec<_>>();
            if failures.is_empty() {
                Ok(())
            } else {
                Err(failures.join("; "))
            }
        });
        cx.spawn(async move |this, cx| {
            let result = match tokio::time::timeout(std::time::Duration::from_secs(15), drain).await
            {
                Ok(Ok(result)) => result,
                Ok(Err(_)) => Err("Runtime cleanup task failed".into()),
                Err(_) => Err("Runtime cleanup was not acknowledged within 15 seconds".into()),
            };
            let _ = this.update(cx, |this, cx| match result {
                Ok(()) => {
                    if let Err(error) = this.tx.send(GuiIntent::Quit) {
                        this.workspace_restart_failed(error.message().into(), cx);
                    }
                }
                Err(message) => this.workspace_restart_failed(message, cx),
            });
        })
        .detach();
    }

    pub(super) fn workspace_restart_failed(&mut self, message: String, cx: &mut Context<Self>) {
        self.workspaces.frozen = true;
        self.workspaces.failure = Some(if self.software_update.restarting() {
            format!("{} {message}", tr("Rustman could not restart. The update was not installed."))
        } else {
            format!("{message}. Rustman did not restart. The selected directory remains saved for the next launch; old runtime admission remains closed.")
        });
        cx.notify();
    }
}

fn workspace_path(label: &'static str, path: &std::path::Path) -> impl IntoElement {
    h_flex()
        .id(label)
        .w_full()
        .min_w_0()
        .items_start()
        .gap_2()
        .child(Label::new(format!("{}:", tr(label))).flex_none().text_sm())
        .child(
            Label::new(path.display().to_string())
                .flex_1()
                .min_w_0()
                .whitespace_normal()
                .text_sm(),
        )
}
