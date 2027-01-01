//! Nonblocking update UI. Only the updater handles release metadata and files.
use super::*;
use crate::updater::{self, Failure, Progress, Release, Staged};
use gpui_kit::component::{
    dialog::DialogButtonProps, label::Label, progress::Progress as ProgressBar, switch::Switch,
    Disableable as _, StyledExt as _,
};
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

const RELEASES: &str = "https://github.com/hinextxx/Rustman/releases/latest";

enum Status {
    Idle,
    Checking,
    Current,
    Failed(Failure),
    Available(Release),
    Downloading {
        progress: Option<Progress>,
        cancel: CancellationToken,
    },
    Ready(Release, Box<Staged>),
    Installing,
}

fn recovery(reason: Failure) -> &'static str {
    match reason {
        Failure::Network => "Check your internet connection and retry the update.",
        Failure::Storage => "Free space on the installation drive, then check for updates again.",
        Failure::Access => {
            "Use a writable installation folder. Close other Rustman instances and retry."
        }
        Failure::Signature => {
            "Invalid update signature. Keep this version and check GitHub Releases."
        }
        Failure::Check => "Could not check for updates. Try again or open GitHub Releases.",
        Failure::Download => "Download or verification failed. Check for updates to retry.",
    }
}

// The status machine admits one network job at a time. A slow request must not
// hold Tokio's blocking pool open when the desktop runtime shuts down.
fn background<T: Send + 'static>(
    name: &str,
    run: impl FnOnce() -> T + Send + 'static,
) -> oneshot::Receiver<T> {
    let (tx, rx) = oneshot::channel();
    // A failed spawn or panic drops the sender, reported as a failed check/download.
    let _ = std::thread::Builder::new()
        .name(name.to_owned())
        .spawn(move || {
            if !tx.is_closed() {
                let _ = tx.send(run());
            }
        });
    rx
}

pub(super) struct SoftwareUpdate {
    pub(super) check_on_startup: bool,
    enabled: bool,
    startup_pending: bool,
    status: Status,
    // Only a successful save of this exact generation can begin the shutdown.
    saving: Option<u64>,
}

impl SoftwareUpdate {
    pub(super) fn new(check_on_startup: bool, session_loaded: bool) -> Self {
        Self {
            check_on_startup,
            enabled: updater::enabled(),
            startup_pending: session_loaded,
            status: Status::Idle,
            saving: None,
        }
    }

    pub(super) fn has_offer(&self) -> bool {
        matches!(self.status, Status::Available(_) | Status::Ready(..))
    }

    pub(super) fn restarting(&self) -> bool {
        self.saving.is_some() || matches!(self.status, Status::Installing)
    }

    pub(super) fn cancel_download(&self) {
        if let Status::Downloading { cancel, .. } = &self.status {
            cancel.cancel();
        }
    }

    fn can_check(&self) -> bool {
        self.enabled
            && matches!(
                self.status,
                Status::Idle | Status::Current | Status::Failed(_) | Status::Available(_)
            )
    }
}

impl RustmanAppView {
    pub(super) fn on_update_startup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.software_update.startup_pending
            || !self.has_applied_snapshot
            || !self.workspaces.ready_for_update()
            || self.shutdown_pending
        {
            return;
        }
        self.software_update.startup_pending = false;
        cx.on_next_frame(window, |this, _, cx| {
            if this.shutdown_pending || this.workspaces.frozen {
                return;
            }
            // A window alone is insufficient. Recovery screens never acknowledge a launch.
            if updater::awaiting_confirmation() {
                if !updater::confirm_launch() {
                    cx.quit();
                    return;
                }
                cx.notify();
            }
            if this.software_update.check_on_startup
                && matches!(this.software_update.status, Status::Idle)
            {
                this.check_for_updates(cx);
            }
        });
    }

    fn check_for_updates(&mut self, cx: &mut Context<Self>) {
        if !self.software_update.can_check() || self.shutdown_pending || self.workspaces.frozen {
            return;
        }
        self.software_update.status = Status::Checking;
        cx.spawn(async move |this, cx| {
            let result = background("rustman-update-check", updater::check).await;
            let _ = this.update(cx, |this, cx| {
                this.software_update.status = match result {
                    Ok(Ok(Some(release))) => Status::Available(release),
                    Ok(Ok(None)) => Status::Current,
                    Ok(Err(error)) => Status::Failed(Failure::classify(&error, Failure::Check)),
                    Err(_) => Status::Failed(Failure::Check),
                };
                if this.software_update.has_offer()
                    && this.active_module != AppModule::Settings
                    && !this.shutdown_pending
                    && !this.workspaces.frozen
                {
                    this.set_local_toast_message(
                        tr("A Rustman update is available in Settings → General."),
                        cx,
                    );
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn download_update(&mut self, cx: &mut Context<Self>) {
        let Status::Available(release) = &self.software_update.status else {
            return;
        };
        let release = release.clone();
        let cancel = CancellationToken::new();
        self.software_update.status = Status::Downloading {
            progress: None,
            cancel: cancel.clone(),
        };
        // Coalesce frequent byte notifications without blocking the download or the event loop.
        let (tx, mut progress) = tokio::sync::watch::channel(None);
        let job = background("rustman-update-download", move || {
            let staged = updater::download(&release, move |p| {
                !cancel.is_cancelled() && tx.send(Some(p)).is_ok()
            });
            (release, staged)
        });
        cx.spawn(async move |this, cx| {
            while progress.changed().await.is_ok() {
                let latest = *progress.borrow_and_update();
                if this
                    .update(cx, |this, cx| {
                        if let Status::Downloading { progress, .. } =
                            &mut this.software_update.status
                        {
                            *progress = latest;
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    return;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(80))
                    .await;
            }
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                let Status::Downloading { cancel, .. } = &this.software_update.status else {
                    return;
                };
                let cancelled = cancel.is_cancelled();
                this.software_update.status = match result {
                    Ok((release, _)) if cancelled => Status::Available(release),
                    Ok((release, Ok(stage))) => Status::Ready(release, Box::new(stage)),
                    Ok((_, Err(error))) => {
                        Status::Failed(Failure::classify(&error, Failure::Download))
                    }
                    Err(_) => Status::Failed(Failure::Download),
                };
                if !cancelled && !this.shutdown_pending && !this.workspaces.frozen {
                    if this.software_update.has_offer() {
                        this.set_local_toast_message(
                            tr("Update verified. Open Settings to install and restart."),
                            cx,
                        );
                    } else if let Status::Failed(reason) = this.software_update.status {
                        this.set_local_toast_message(tr(recovery(reason)), cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn confirm_update_restart(&self, cx: &mut Context<Self>) {
        let Status::Ready(release, _) = &self.software_update.status else {
            return;
        };
        let title = format!(
            "{} · Rustman {}",
            tr("Install and restart"),
            release.version
        );
        let view = cx.entity();
        self.open_deferred_confirmation(cx, move |dialog, window, _| {
            let layout = ui_layout::DialogLayout::new(window.viewport_size(), px(540.));
            let submit = view.clone();
            layout.frame(dialog)
                .title(title.clone())
                .child(layout.content().child(Label::new(tr(
                    "Close other Rustman instances first. Rustman will save drafts, close connections and services, install the verified update and reopen."
                )).whitespace_normal()))
                .confirm()
                .button_props(DialogButtonProps::default().show_cancel(true)
                    .ok_text(tr("Install and restart")).cancel_text(tr("Cancel")))
                .on_ok(move |_, _, cx| {
                    submit.update(cx, |this, cx| this.save_before_update(cx));
                    true
                })
        });
    }

    fn save_before_update(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.software_update.status, Status::Ready(..))
            || self.software_update.restarting()
        {
            return;
        }
        if !self.workspaces.ready_for_update()
            || self.shutdown_pending
            || self.backup.busy
            || self.runner.as_ref().is_some_and(|r| r.running.is_some())
            || self.environment_editor_blocks_shutdown(cx)
            || self.has_unsaved_scenario(cx)
            || self.command_admission_blocked
        {
            self.set_local_error_message(
                tr("Finish pending work and save or discard editor changes before updating."),
                cx,
            );
            return;
        }
        if !self.ensure_point_cells_finished(cx) {
            return;
        }
        let Some(save) = self.prepare_restart_session(true, cx) else {
            return;
        };
        if let Err(error) = self.tx.send(save) {
            self.set_local_error_message(error.message(), cx);
            return;
        }
        self.software_update.saving = Some(self.session_save_generation);
        self.workspaces.frozen = true;
        let generation = self.session_save_generation;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_secs(15))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.software_update.saving == Some(generation) {
                    this.pause_update_on_save_error(cx);
                }
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn pause_update_on_save_error(&mut self, cx: &mut Context<Self>) {
        // Individual protocol drafts are saved first, in order on the controller's queue.
        // A later successful GUI session write must not hide a rejected draft.
        if !self.workspaces.restart && self.software_update.saving.take().is_some() {
            self.workspaces.frozen = false;
            // Ignore a late success for an already aborted request.
            self.session_save_generation = self.session_save_generation.wrapping_add(1);
            self.set_local_error_message(tr("Drafts were not saved. The update is paused."), cx);
        }
    }

    pub(super) fn update_session_saved(
        &mut self,
        generation: u64,
        saved: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.software_update.saving != Some(generation) {
            return false;
        }
        if !saved || self.session_save_generation != generation {
            self.pause_update_on_save_error(cx);
        } else {
            self.begin_restart(cx);
        }
        true
    }

    pub(super) fn install_after_shutdown(&mut self, cx: &mut Context<Self>) {
        // Quit is the host's acknowledgement that storage and owned services have closed.
        if !self.workspaces.restart || self.workspaces.failure.is_some() {
            self.workspace_restart_failed(tr("Shutdown was not acknowledged.").to_string(), cx);
            return;
        }
        let Status::Ready(_, staged) =
            std::mem::replace(&mut self.software_update.status, Status::Installing)
        else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let result =
                tokio::task::spawn_blocking(move || updater::install_and_relaunch(*staged)).await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(Ok(())) => cx.quit(),
                _ => this.workspace_restart_failed(
                    tr("Quit and reopen Rustman to try again.").into(),
                    cx,
                ),
            });
        })
        .detach();
    }

    fn show_release_notes(&self, cx: &mut Context<Self>) {
        let (Status::Available(release) | Status::Ready(release, _)) = &self.software_update.status
        else {
            return;
        };
        let notes = release.notes.clone();
        let title = format!("Rustman {} · {}", release.version, tr("Release notes"));
        self.open_deferred_dialog(cx, move |dialog, window, _| {
            let layout = ui_layout::DialogLayout::new(window.viewport_size(), px(680.));
            // Treat remote notes as text. Never render remote images or interpret links.
            layout.frame(dialog).title(title.clone()).child(
                layout.scrolling_form(px(360.)).child(
                    Label::new(notes.clone())
                        .whitespace_normal()
                        .selectable(true),
                ),
            )
        });
    }

    pub(super) fn render_software_update(&self, cx: &Context<Self>) -> impl IntoElement {
        let state = &self.software_update;
        let section = v_flex()
            .id("software-update")
            .w_full()
            .min_w_0()
            .gap_2()
            .child(
                h_flex()
                    .items_center()
                    .gap_2()
                    .flex_wrap()
                    .child(Label::new(tr("Software updates")).font_semibold())
                    .child(
                        Label::new(concat!("Rustman ", env!("CARGO_PKG_VERSION")))
                            .text_sm()
                            .text_color(cx.theme().muted_foreground),
                    ),
            );
        let releases = Button::new("update-releases")
            .label("GitHub Releases")
            .on_click(|_, _, cx| cx.open_url(RELEASES));
        if !state.enabled {
            return section.child(
                h_flex()
                    .items_center()
                    .gap_2()
                    .flex_wrap()
                    .child(releases)
                    .child(
                        Label::new(tr(
                            "In-app updates require an official build with an update key.",
                        ))
                        .whitespace_normal()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground),
                    ),
            );
        }

        let mut controls = h_flex().items_center().gap_2().flex_wrap();
        let mut section = section
            .child(Switch::new("update-startup")
                .label(tr("Check for updates at startup"))
                .checked(state.check_on_startup)
                .on_click(cx.listener(|this, checked: &bool, _, cx| {
                    this.software_update.check_on_startup = *checked;
                    this.schedule_gui_session_save(cx);
                    cx.notify();
                })))
            .child(Label::new(tr("Checks use GitHub Releases. Downloads and restarts require your approval. This setting is saved per workspace."))
                .whitespace_normal().text_xs().text_color(cx.theme().muted_foreground));
        match &state.status {
            Status::Idle => {}
            Status::Checking => {
                controls = controls.child(
                    Button::new("update-checking")
                        .label(tr("Checking for updates..."))
                        .loading(true)
                        .disabled(true),
                );
            }
            Status::Current => {
                section = section.child(Label::new(tr("Rustman is up to date.")).text_sm());
            }
            Status::Failed(reason) => {
                section = section.child(
                    Label::new(tr(recovery(*reason)))
                        .text_sm()
                        .whitespace_normal()
                        .text_color(cx.theme().danger),
                );
            }
            Status::Available(release) | Status::Ready(release, _) => {
                let ready = matches!(state.status, Status::Ready(..));
                let label = if ready {
                    "Verified update"
                } else {
                    "Update available"
                };
                let mut details = format!("{} · Rustman {}", tr(label), release.version);
                let selected = match &state.status {
                    Status::Ready(_, stage) => Some(stage.delta),
                    _ => None,
                };
                if let Some(size) = release.delta_size.filter(|_| selected != Some(false)) {
                    details.push_str(&format!(" · {} {}", tr("Delta"), bytes(size)));
                }
                if selected != Some(true) {
                    details.push_str(&format!(
                        " · {} {}",
                        tr("Full package"),
                        bytes(release.size)
                    ));
                }
                section = section.child(Label::new(details).whitespace_normal().text_sm());
                controls = controls.child(if ready {
                    Button::new("update-install")
                        .primary()
                        .label(tr("Install and restart"))
                        .on_click(cx.listener(|this, _, _, cx| this.confirm_update_restart(cx)))
                } else {
                    Button::new("update-download")
                        .primary()
                        .label(tr("Download update"))
                        .on_click(cx.listener(|this, _, _, cx| this.download_update(cx)))
                });
                if !release.notes.trim().is_empty() {
                    controls = controls.child(
                        Button::new("update-notes")
                            .label(tr("Release notes"))
                            .on_click(cx.listener(|this, _, _, cx| this.show_release_notes(cx))),
                    );
                }
            }
            Status::Downloading { progress, cancel } => {
                let mut bar =
                    ProgressBar::new("update-progress").accessibility_label(tr("Download update"));
                let detail = if let Some(p) = progress.filter(|p| p.total != 0) {
                    let percent = (100.0_f64 * p.downloaded as f64 / p.total as f64).min(100.);
                    bar = bar.value(percent as f32);
                    let kind = if p.delta {
                        tr("Delta")
                    } else {
                        tr("Full package")
                    };
                    if p.downloaded == p.total {
                        bar = bar.loading(true);
                        format!("{kind} · {}", tr("Verifying update..."))
                    } else {
                        format!(
                            "{kind} · {} / {} · {percent:.0}%",
                            bytes(p.downloaded),
                            bytes(p.total)
                        )
                    }
                } else {
                    bar = bar.loading(true);
                    tr("Downloading and verifying...").to_string()
                };
                return section
                    .child(Label::new(detail).text_sm().whitespace_normal())
                    .child(bar)
                    .child(
                        h_flex().child(
                            Button::new("update-cancel")
                                .label(tr("Cancel download"))
                                .loading(cancel.is_cancelled())
                                .disabled(cancel.is_cancelled())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.software_update.cancel_download();
                                    cx.notify();
                                })),
                        ),
                    );
            }
            Status::Installing => {}
        }
        if state.can_check() {
            controls = controls.child(
                Button::new("update-check")
                    .label(tr("Check for updates"))
                    .on_click(cx.listener(|this, _, _, cx| this.check_for_updates(cx))),
            );
        }
        section.child(controls.child(releases))
    }
}

fn bytes(amount: u64) -> String {
    if amount >= 1 << 20 {
        format!("{:.1} MiB", amount as f64 / 1_048_576.)
    } else {
        format!("{:.1} KiB", amount as f64 / 1024.)
    }
}
