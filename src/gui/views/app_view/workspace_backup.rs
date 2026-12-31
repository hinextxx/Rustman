use super::common::default_dialog_directory;
use super::*;
use crate::gui::workspace_backup::{BackupCommand, BackupExtras, BackupUpdate, BACKUP_SCOPE};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::{dialog::DialogButtonProps, label::Label, Disableable as _, WindowExt as _};
use rustman_application::workspace_backup::{ArchivePolicy, ARCHIVE_WARNING};

#[derive(Default)]
pub(super) struct BackupViewState {
    pub(super) busy: bool,
}

impl BackupViewState {
    fn admitted(&mut self, status_error: &mut Option<String>) {
        self.busy = true;
        *status_error = None;
    }
}

impl RustmanAppView {
    pub(super) fn render_workspace_backup_actions(&self, cx: &Context<Self>) -> impl IntoElement {
        v_flex().gap_2()
            .child(Label::new(tr("Export persisted workspace data or restore an inspected archive into a new inactive directory.")).whitespace_normal().text_sm())
            .child(h_flex().gap_2().flex_wrap()
                .child(Button::new("workspace-backup-export").label(tr("Export workspace archive"))
                    .icon(IconName::File).disabled(self.backup.busy)
                    .tooltip(tr("Choose portable or plaintext export; existing files are never overwritten"))
                    .on_click(cx.listener(|this, _, _, cx| this.open_workspace_backup_export(cx))))
                .child(Button::new("workspace-backup-inspect").label(tr("Inspect and restore archive"))
                    .icon(IconName::Folder).disabled(self.backup.busy)
                    .tooltip("Inspect before restoring into a new inactive workspace directory")
                    .on_click(cx.listener(|this, _, _, cx| this.prompt_workspace_archive(cx)))))
            .when(self.backup.busy, |this| this.child(Label::new(tr("Workspace archive operation in progress...")).text_sm()))
    }

    fn queue_workspace_backup(&mut self, command: BackupCommand, cx: &mut Context<Self>) {
        if self.command_admission_blocked {
            self.backup.busy = false;
            self.set_local_error_message(
                "Resolve the unqueued editor change before using workspace archives",
                cx,
            );
            return;
        }
        let mut intents = Vec::new();
        let mut command = command;
        if let BackupCommand::Export {
            extras,
            session_generation,
            ..
        } = &mut command
        {
            if extras.host_state {
                self.session_save_generation = self.session_save_generation.wrapping_add(1);
                *session_generation = Some(self.session_save_generation);
                intents.push(GuiIntent::SaveGuiSession {
                    session: Box::new(self.gui_session_data(cx)),
                    generation: self.session_save_generation,
                    acknowledge: false,
                });
            }
        }
        intents.push(GuiIntent::WorkspaceBackup(command));
        match self.tx.send_batch(intents) {
            Ok(()) => {
                self.backup.admitted(&mut self.local_status_error);
                self.set_local_toast_message("Processing workspace archive...", cx);
            }
            Err(error) => {
                self.backup.busy = false;
                self.set_local_error_message(error.message(), cx);
            }
        }
        cx.notify();
    }

    fn open_workspace_backup_export(&mut self, cx: &mut Context<Self>) {
        // Root can build the dialog while this view is leased for rendering.
        // Keep transient choices in a dialog-owned entity, not the parent view.
        let choices = cx.new(|_| BackupExtras::default());
        let view = cx.entity();
        self.open_deferred_dialog(cx, move |dialog, window, cx| {
            let layout = ui_layout::DialogLayout::new(window.viewport_size(), px(680.));
            let portable = view.clone();
            let plaintext = view.clone();
            let host_toggle = choices.clone();
            let history_toggle = choices.clone();
            let plaintext_choices = choices.clone();
            let extras = *choices.read(cx);
            layout.frame(dialog).title(tr("Export workspace archive"))
                .child(layout.content().gap_3()
                .child(layout.pane(px(260.)).overflow_y_scrollbar()
                    .child(layout.content().pr_3().gap_3()
                        .child(Label::new(BACKUP_SCOPE).whitespace_normal())
                        .child(Label::new(tr("Saved response captures are excluded from workspace archives. They are independent, potentially sensitive response records.")).whitespace_normal())
                        .child(Label::new(ARCHIVE_WARNING).whitespace_normal())
                        .child(Label::new(tr("Choose a new filename. Even if the native picker offers Replace, Rustman will reject an existing destination.")).whitespace_normal())))
                .child(v_flex().gap_2()
                    .child(Checkbox::new("backup-include-host").label(tr("Plaintext: include GUI preferences and service definitions"))
                        .checked(extras.host_state).on_click(move |checked, window, cx| {
                            host_toggle.update(cx, |extras, cx| { extras.host_state = *checked; cx.notify(); });
                            window.refresh();
                        }))
                    .child(Checkbox::new("backup-include-history").label(tr("Plaintext: include saved history and Runner summaries"))
                        .checked(extras.history).on_click(move |checked, window, cx| {
                            history_toggle.update(cx, |extras, cx| { extras.history = *checked; cx.notify(); });
                            window.refresh();
                        })))
                .child(v_flex().gap_2()
                    .child(Button::new("workspace-backup-portable").primary().label(tr("Export portable archive"))
                        .on_click(move |_, window, cx| {
                            window.close_dialog(cx);
                            portable.update(cx, |this, cx| this.prompt_workspace_backup_destination(ArchivePolicy::Portable, BackupExtras::default(), cx));
                        }))
                    .child(Button::new("workspace-backup-plaintext").label(tr("Export plaintext with saved credentials and recovery"))
                        .on_click(move |_, window, cx| {
                            let extras = *plaintext_choices.read(cx);
                            window.close_dialog(cx);
                            plaintext.update(cx, |this, cx| this.prompt_workspace_backup_destination(ArchivePolicy::Plaintext, extras, cx));
                        }))))
        });
    }

    fn prompt_workspace_backup_destination(
        &mut self,
        policy: ArchivePolicy,
        extras: BackupExtras,
        cx: &mut Context<Self>,
    ) {
        self.backup.busy = true;
        let picker =
            cx.prompt_for_new_path(&default_dialog_directory(), Some("rustman-workspace.json"));
        cx.spawn(async move |this, cx| {
            let result = picker.await;
            let _ = this.update(cx, |this, cx| {
                this.restore_workspace_focus(cx);
                this.backup.busy = false;
                match result {
                    Ok(Ok(Some(path))) => this.queue_workspace_backup(
                        BackupCommand::Export {
                            path,
                            policy,
                            extras,
                            session_generation: None,
                        },
                        cx,
                    ),
                    Ok(Ok(None)) => this.set_local_toast_message(
                        "Archive export canceled; no file was written",
                        cx,
                    ),
                    _ => {
                        this.set_local_error_message("Could not select an archive destination", cx)
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn prompt_workspace_archive(&mut self, cx: &mut Context<Self>) {
        self.backup.busy = true;
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Inspect workspace archive".into()),
        });
        cx.spawn(async move |this, cx| {
            let result = picker.await;
            let _ = this.update(cx, |this, cx| {
                this.restore_workspace_focus(cx);
                this.backup.busy = false;
                match result {
                    Ok(Ok(Some(paths))) if !paths.is_empty() => this.queue_workspace_backup(
                        BackupCommand::Inspect {
                            path: paths[0].clone(),
                        },
                        cx,
                    ),
                    Ok(Ok(_)) => this.set_local_toast_message(
                        "Archive inspection canceled; workspace unchanged",
                        cx,
                    ),
                    _ => this.set_local_error_message("Could not select an archive", cx),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn prompt_workspace_restore_parent(&mut self, preview_id: uuid::Uuid, cx: &mut Context<Self>) {
        self.backup.busy = true;
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Choose parent for a new restored workspace".into()),
        });
        cx.spawn(async move |this, cx| {
            let result = picker.await;
            let _ = this.update(cx, |this, cx| {
                this.restore_workspace_focus(cx);
                this.backup.busy = false;
                match result {
                    Ok(Ok(Some(paths))) if !paths.is_empty() => this.queue_workspace_backup(
                        BackupCommand::Restore {
                            preview_id,
                            parent: paths[0].clone(),
                        },
                        cx,
                    ),
                    result => {
                        let _ = this
                            .tx
                            .send(GuiIntent::WorkspaceBackup(BackupCommand::Discard {
                                preview_id,
                            }));
                        if matches!(result, Ok(Ok(_))) {
                            this.set_local_toast_message(
                                "Restore canceled; workspace unchanged",
                                cx,
                            );
                        } else {
                            this.set_local_error_message(
                                "Could not select a restore parent; inspect the archive again",
                                cx,
                            );
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn apply_workspace_backup_update(
        &mut self,
        update: BackupUpdate,
        cx: &mut Context<Self>,
    ) {
        self.backup.busy = false;
        match update {
            BackupUpdate::Exported => {
                self.set_local_toast_message("Workspace archive exported to a new file", cx)
            }
            BackupUpdate::Failed { message } => self.set_local_error_message(message, cx),
            BackupUpdate::Preview {
                preview_id,
                summary,
                policy,
                options,
            } => {
                self.set_local_toast_message(
                    "Archive inspected; review before choosing a restore parent",
                    cx,
                );
                let view = cx.entity();
                self.open_deferred_confirmation(cx, move |dialog, window, _| {
                    let confirm = view.clone();
                    let cancel = view.clone();
                    let layout = ui_layout::DialogLayout::new(window.viewport_size(), px(700.));
                    layout.frame(dialog).title(tr("Restore inspected workspace"))
                        .child(layout.pane(px(300.)).overflow_y_scrollbar().child(layout.content().pr_3().gap_3()
                            .child(Label::new(format!("{} collections / {} requests / {} environments / {} Runner profiles", summary.collections, summary.requests, summary.environments, summary.profiles)).whitespace_normal())
                            .child(Label::new(format!("Policy: {policy:?}. Recovery: {} drafts. History: {} entries / {} reports. Host state: {}.", summary.recovery_drafts, summary.history, summary.reports, options.host_state)).whitespace_normal())
                            .child(Label::new(tr("Creates a new private subdirectory inside the parent you choose. It never replaces an existing database, changes the active workspace, starts services or executes requests. You can inspect the result before opening it separately.")).whitespace_normal())
                            .child(Label::new(ARCHIVE_WARNING).whitespace_normal())))
                        .confirm().close_button(false).keyboard(false)
                        .button_props(DialogButtonProps::default().show_cancel(true).ok_text(tr("Choose restore parent")).cancel_text(tr("Cancel")))
                        .on_ok(move |_, _, cx| {
                            confirm.update(cx, |this, cx| this.prompt_workspace_restore_parent(preview_id, cx));
                            true
                        })
                        .on_cancel(move |_, _, cx| {
                            cancel.update(cx, |this, cx| {
                                let _ = this.tx.send(GuiIntent::WorkspaceBackup(BackupCommand::Discard { preview_id }));
                                this.set_local_toast_message("Restore canceled; workspace unchanged", cx);
                            });
                            true
                        })
                });
            }
            BackupUpdate::Restored { directory } => {
                let view = cx.entity();
                self.set_local_toast_message(
                    "Workspace restored and verified; current workspace unchanged",
                    cx,
                );
                self.open_deferred_dialog(cx, move |dialog, window, _| {
                    let path = directory.clone();
                    let copy = view.clone();
                    let layout = ui_layout::DialogLayout::new(window.viewport_size(), px(680.));
                    layout.frame(dialog).title(tr("Restored workspace is ready"))
                        .child(layout.pane(px(180.)).overflow_y_scrollbar().child(layout.content().pr_3().gap_3()
                            .child(Label::new(directory.display().to_string()).whitespace_normal())
                            .child(Label::new(tr("The new database passed two reopen/verification checks. It is not active. To activate it, open Local workspaces in Settings and select this directory. No existing workspace has been replaced.")).whitespace_normal())))
                        .child(Button::new("workspace-restore-copy-path").label(tr("Copy restored directory"))
                            .icon(IconName::Copy).on_click(move |_, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(path.display().to_string()));
                                copy.update(cx, |this, cx| this.set_local_toast_message("Restored directory copied", cx));
                            }))
                });
            }
        }
        cx.notify();
    }
}
