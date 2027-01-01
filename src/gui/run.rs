use gpui_kit::*;
use gpui_kit::component::{ActiveTheme, Theme, ThemeMode, TitleBar};

use std::fs::OpenOptions;
use std::io::Write;
use std::num::NonZeroUsize;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::Arc;

fn log_to_file(path: &std::path::Path, msg: &str) {
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(file, "{msg}");
    }
}

use crate::gui::actions::{
    CloseTab, FocusEndpoint, NewTab, NextTab, OpenGraphql, OpenIndustrial,
    OpenIndustrialServices, OpenNetworkServices, OpenRealtime, OpenRest, OpenSettings,
    PreviousTab, Quit, Reload, Save, Send, ShowShortcuts,
};
use crate::gui::assets::Assets;
use crate::gui::intent::GuiIntent;
use crate::gui::native_controller::NativeGuiController;
use crate::gui::session::GuiSessionData;
use crate::gui::storage::{NativeStorageOpen, NativeStorageSession};
use crate::gui::update::{GuiUpdate, GuiUpdateSender};
use crate::gui::views::app_view::{RustmanAppDependencies, RustmanAppView};
use crate::gui::APP_DISPLAY_NAME;

enum StartedController {
    Native {
        controller: Box<NativeGuiController>,
        storage: Box<NativeStorageSession>,
        session_loaded: bool,
    },
    Blocked(BlockedController),
}

impl StartedController {
    async fn run(self) -> Result<(), String> {
        match self {
            Self::Native {
                controller,
                storage,
                ..
            } => {
                controller.run().await?;
                storage.close().await
            }
            Self::Blocked(controller) => { controller.run().await; Ok(()) },
        }
    }
}

struct BlockedController {
    rx: crate::gui::intent::GuiIntentReceiver,
    tx: GuiUpdateSender,
    message: String,
    preview: Option<String>,
    recovery: Option<Box<crate::gui::storage::WorkspaceRecoverySession>>,
}

impl BlockedController {
    async fn run(mut self) {
        let shutdown = self.rx.controls().shutdown();
        let tx = self.tx.clone();
        tokio::select! {
            biased;
            _ = shutdown.cancelled() => {},
            _ = self.run_loop() => {},
        }
        if let Some(recovery) = self.recovery.take() { recovery.close().await; }
        drop(tx);
    }

    async fn run_loop(&mut self) {
        let _ = self.tx.send(GuiUpdate::Snapshot(Box::default())).await;
        if let Some(recovery) = self.recovery.as_mut() {
            match recovery.manager.execute(crate::gui::workspaces::WorkspaceCommand::Info).await {
                Ok(update) => { let _ = self.tx.send(GuiUpdate::Workspace(update)).await; }
                Err(message) => { let _ = self.tx.send(GuiUpdate::Feedback(crate::gui::update::ActionFeedback::error(message))).await; }
            }
        }
        loop {
            let intent = tokio::select! {
                _ = self.tx.closed() => break,
                intent = self.rx.recv() => intent,
            };
            let Some(intent) = intent else { break };
            match intent {
                GuiIntent::Workspace(command) => {
                    let update = if let Some(recovery) = self.recovery.as_mut() {
                        recovery.manager.execute(command).await.unwrap_or_else(|message| crate::gui::workspaces::WorkspaceUpdate::Failed { message, pending: recovery.manager.preview() })
                    } else {
                        crate::gui::workspaces::WorkspaceUpdate::Failed { message: self.message.clone(), pending: None }
                    };
                    let _ = self.tx.send(GuiUpdate::Workspace(update)).await;
                }
                GuiIntent::WorkspaceBackup(_) => {
                    let _ = self.tx.send(GuiUpdate::WorkspaceBackup(
                        crate::gui::workspace_backup::BackupUpdate::Failed { message: self.message.clone() }
                    )).await;
                }
                GuiIntent::Quit | GuiIntent::ForceQuit => break,
                GuiIntent::PreviewNativeMigration => {
                    if let Some(content) = self.preview.clone() {
                        let _ = self
                            .tx
                            .send(GuiUpdate::NativeMigrationPreview { content })
                            .await;
                    } else {
                        let _ = self
                            .tx
                            .send(GuiUpdate::Feedback(crate::gui::update::ActionFeedback::error(self.message.clone())))
                            .await;
                    }
                }
                _ => {
                    let _ = self
                        .tx
                        .send(GuiUpdate::Feedback(crate::gui::update::ActionFeedback::error(self.message.clone())))
                        .await;
                }
            }
        }
    }
}

async fn load_native_controller(
    mut storage: NativeStorageSession,
    rx: crate::gui::intent::GuiIntentReceiver,
    tx: GuiUpdateSender,
    notice: Option<String>,
) -> (StartedController, GuiSessionData, Option<String>) {
    let workspace = match rustman_application::desktop_workspace::DesktopWorkspace::load(
        storage.workspace_id(),
        storage.records(),
    )
    .await
    {
        Ok(workspace) => workspace,
        Err(error) => {
            let message = format!("Native workspace could not be opened: {error}");
            let _ = storage.close().await;
            return (
                StartedController::Blocked(BlockedController {
                    rx,
                    tx,
                    message: message.clone(),
                    preview: None,
                    recovery: None,
                }),
                GuiSessionData::default(),
                Some(message),
            );
        }
    };
    let manager = match storage.take_workspace_manager().await {
        Ok(manager) => manager,
        Err(message) => {
            let _ = storage.close().await;
            return (StartedController::Blocked(BlockedController { rx, tx, message: message.clone(), preview: None, recovery: None }), GuiSessionData::default(), Some(message));
        }
    };
    let (mut controller, session, session_error) =
        NativeGuiController::load(workspace, storage.records(), rx, tx).await;
    controller.configure_workspaces(manager);
    (
        StartedController::Native {
            controller: Box::new(controller),
            storage: Box::new(storage),
            session_loaded: session_error.is_none(),
        },
        session,
        combine_startup_errors(notice, session_error),
    )
}

fn combine_startup_errors(first: Option<String>, second: Option<String>) -> Option<String> {
    match (first, second) {
        (Some(first), Some(second)) => Some(format!("{first}; {second}")),
        (Some(message), None) | (None, Some(message)) => Some(message),
        (None, None) => None,
    }
}

struct FallbackView;

// The Kit owns Root and overlays; this entity holds either application view.
struct WindowContent(AnyView);

impl Render for WindowContent {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.0.clone()
    }
}

impl Render for FallbackView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .bg(cx.theme().background)
            .child(div().p_6().text_sm().child("GUI fallback view"))
    }
}

pub fn run_native_gui() -> anyhow::Result<()> {
    crate::gui::relaunch::validate_development_launch().map_err(anyhow::Error::msg)?;
    #[cfg(feature = "acceptance")]
    let native_started = std::time::Instant::now();
    rustman_network::install_tls_provider();
    let log_path = Arc::new(crate::gui::installation::gui_log_path().map_err(anyhow::Error::msg)?);
    let log_path_for_app = Arc::clone(&log_path);
    log_to_file(&log_path, "GUI: run_gui entered");

    let panic_log_path = Arc::clone(&log_path);
    std::panic::set_hook(Box::new(move |info| {
        log_to_file(&panic_log_path, &format!("GUI: panic: {info}"));
        if std::env::var("RUSTMAN_DEV_NATIVE").as_deref() == Ok("1") {
            log_to_file(
                &panic_log_path,
                &format!("GUI: native panic backtrace: {}", std::backtrace::Backtrace::force_capture()),
            );
        }
    }));

    let (tx_intent, rx_intent) = crate::gui::intent::intent_channel();
    let (tx_update, rx_update) = crate::gui::update::update_channel();

    let nats = rustman_application::nats::NatsService::with_artifacts(rustman_network::nats::NatsAdapter, rustman_infrastructure::artifact::TokioArtifactReader);
    let nats_shutdown = nats.clone();
    let redis = rustman_application::redis::RedisServices::with_artifacts(
        rustman_network::redis::RedisAdapter,
        rustman_network::redis::RedisPubSubAdapter,
        rustman_network::redis::RedisPublishAdapter,
        rustman_network::redis::RedisWriteAdapter,
        rustman_infrastructure::artifact::TokioArtifactReader,
    );
    let redis_shutdown = redis.clone();
    let (startup_tx, startup_rx) = tokio::sync::oneshot::channel();
    tokio::spawn(async move {
        let (controller, session, error) = match crate::gui::storage::open_native_storage().await {
            Ok(NativeStorageOpen::Ready(storage)) => {
                load_native_controller(storage, rx_intent, tx_update.clone(), None).await
            }
            Ok(NativeStorageOpen::WorkspaceRecoveryRequired(recovery)) => {
                let message = recovery.message.clone();
                (StartedController::Blocked(BlockedController { rx: rx_intent, tx: tx_update.clone(), message: message.clone(), preview: None, recovery: Some(Box::new(recovery)) }), GuiSessionData::default(), Some(message))
            }
            Ok(NativeStorageOpen::MigrationRequired(migration)) => {
                match migration.migrate_safely().await {
                    Ok(storage) => {
                        load_native_controller(
                            storage,
                            rx_intent,
                            tx_update.clone(),
                            Some("Legacy workspace migrated to native Rustman storage".into()),
                        )
                        .await
                    }
                    Err(failure) => {
                        let preview = failure.session.preview().ok();
                        let message = format!(
                            "Native migration needs explicit input: {}. Legacy storage remains read-only until this is resolved.",
                            failure.message
                        );
                        failure.session.close().await;
                        (
                            StartedController::Blocked(BlockedController {
                                rx: rx_intent,
                                tx: tx_update.clone(),
                                message: message.clone(),
                                preview,
                                recovery: None,
                            }),
                            GuiSessionData::default(),
                            Some(message),
                        )
                    }
                }
            }
            Ok(NativeStorageOpen::ActivationRecoveryRequired(recovery)) => {
                match recovery.recover().await {
                    Ok(storage) => {
                        load_native_controller(
                            storage,
                            rx_intent,
                            tx_update.clone(),
                            Some("Recovered native migration activation".into()),
                        )
                        .await
                    }
                    Err(failure) => {
                        let message =
                            format!("Native migration recovery is required: {}", failure.message);
                        failure.session.close().await;
                        (
                            StartedController::Blocked(BlockedController {
                                rx: rx_intent,
                                tx: tx_update.clone(),
                                message: message.clone(),
                                preview: None,
                    recovery: None,
                            }),
                            GuiSessionData::default(),
                            Some(message),
                        )
                    }
                }
            }
            Err(message) => {
                let message = format!("Native Rustman storage is unavailable: {message}");
                (
                    StartedController::Blocked(BlockedController {
                        rx: rx_intent,
                        tx: tx_update.clone(),
                        message: message.clone(),
                        preview: None,
                    recovery: None,
                    }),
                    GuiSessionData::default(),
                    Some(message),
                )
            }
        };
        // A successful migration can also carry a notice. Startup health must not
        // depend on a message intended for display.
        let loaded = matches!(&controller, StartedController::Native { session_loaded: true, .. });
        if !loaded && crate::updater::awaiting_confirmation() {
            // Never offer recovery or editing while the helper can still roll back.
            match controller {
                StartedController::Native { storage, .. } => { let _ = storage.close().await; }
                StartedController::Blocked(blocked) => {
                    if let Some(recovery) = blocked.recovery { recovery.close().await; }
                }
            }
            return;
        }
        if startup_tx.send((session, error, loaded)).is_ok() {
            let result = controller.run().await;
            let cleanup = nats_shutdown.shutdown().await.map_err(|error| error.to_string());
            let redis_cleanup = redis_shutdown.shutdown().await.map_err(|error| error.to_string());
            let result = result.and(cleanup).and(redis_cleanup);
            let _ = tx_update.send(match result {
                Ok(()) => GuiUpdate::Quit,
                Err(message) => GuiUpdate::HostShutdownFailed { message },
            }).await;
        }
    });

    let (network_runtime, network_events) = rustman_protocol_runtime::spawn_protocol_runtime(vec![
        rustman_protocol_runtime::AdapterRegistration::of::<rustman_network::GraphqlAdapter>(),
        rustman_protocol_runtime::AdapterRegistration::of::<rustman_network::SseAdapter>(),
        rustman_protocol_runtime::AdapterRegistration::of::<rustman_network::SocketIoAdapter>(),
        rustman_protocol_runtime::AdapterRegistration::of::<rustman_network::MqttAdapter>(),
        rustman_protocol_runtime::AdapterRegistration::of::<rustman_network::SerialAdapter>(),
        rustman_protocol_runtime::AdapterRegistration::of::<rustman_network::TcpAdapter>(),
        rustman_protocol_runtime::AdapterRegistration::of::<rustman_network::UdpAdapter>(),
    ]);
    let network = rustman_application::sessions::network_sessions(network_runtime, network_events);
    let coap = rustman_application::coap::CoapService::new(rustman_network::coap::CoapClient::new(tokio::runtime::Handle::current()));
    let grpc = rustman_application::grpc::GrpcService::new(rustman_network::grpc::GrpcClient::new(
        tokio::runtime::Handle::current(),
    ));
    let local_services = rustman_infrastructure::simulator::assemble_local_simulators(
        NonZeroUsize::new(8).expect("local simulator capacity is non-zero"),
    );

    let gui_app = gpui_kit::application().with_assets(Assets);
    log_to_file(&log_path, "GUI: Application created");

    gui_app.run(move |cx| {
        log_to_file(&log_path_for_app, "GUI: on_finish_launching");
        gpui_kit::init(cx);
        let relaunch_available = crate::gui::relaunch::configure(cx);
        log_to_file(&log_path_for_app, if relaunch_available { "GUI: verified workspace relaunch target" } else { "GUI: workspace switch requires explicit reopen" });
        log_to_file(&log_path_for_app, "GUI: gpui_component init");
        let background = crate::gui::relaunch::background_development();
        if background {
            cx.set_activation_policy(ActivationPolicy::Accessory);
        } else {
            cx.activate(true);
        }

        // Keybindings
        cx.bind_keys([
            #[cfg(target_os = "macos")]
            KeyBinding::new("cmd-p", crate::gui::actions::QuickOpen, None),
            #[cfg(not(target_os = "macos"))]
            KeyBinding::new("ctrl-p", crate::gui::actions::QuickOpen, None),
            KeyBinding::new("tab", crate::gui::actions::NextCellControl, Some("RustmanPointCell")),
            KeyBinding::new("shift-tab", crate::gui::actions::PreviousCellControl, Some("RustmanPointCell")),
            KeyBinding::new("ctrl-tab", crate::gui::actions::NextDialogControl, Some(crate::gui::actions::DIALOG_KEY_CONTEXT)),
            KeyBinding::new("ctrl-shift-tab", crate::gui::actions::PreviousDialogControl, Some(crate::gui::actions::DIALOG_KEY_CONTEXT)),
            KeyBinding::new("tab", crate::gui::actions::NextCellControl, Some("RustmanEnvironmentCell")),
            KeyBinding::new("shift-tab", crate::gui::actions::PreviousCellControl, Some("RustmanEnvironmentCell")),
            #[cfg(target_os = "macos")]
            KeyBinding::new("cmd-/", ShowShortcuts, None),
            #[cfg(not(target_os = "macos"))]
            KeyBinding::new("ctrl-/", ShowShortcuts, None),
            #[cfg(target_os = "macos")]
            KeyBinding::new("cmd-q", Quit, None),
            #[cfg(not(target_os = "macos"))]
            KeyBinding::new("alt-f4", Quit, None),
            #[cfg(target_os = "macos")]
            KeyBinding::new("cmd-r", Reload, None),
            #[cfg(not(target_os = "macos"))]
            KeyBinding::new("ctrl-r", Reload, None),
            #[cfg(target_os = "macos")]
            KeyBinding::new("cmd-s", Save, None),
            #[cfg(not(target_os = "macos"))]
            KeyBinding::new("ctrl-s", Save, None),
            #[cfg(target_os = "macos")]
            KeyBinding::new("cmd-enter", Send, None),
            #[cfg(not(target_os = "macos"))]
            KeyBinding::new("ctrl-enter", Send, None),
            #[cfg(target_os = "macos")]
            KeyBinding::new("cmd-t", NewTab, None),
            #[cfg(not(target_os = "macos"))]
            KeyBinding::new("ctrl-t", NewTab, None),
            #[cfg(target_os = "macos")]
            KeyBinding::new("cmd-w", CloseTab, None),
            #[cfg(not(target_os = "macos"))]
            KeyBinding::new("ctrl-w", CloseTab, None),
            #[cfg(target_os = "macos")]
            KeyBinding::new("cmd-alt-right", NextTab, None),
            #[cfg(not(target_os = "macos"))]
            KeyBinding::new("ctrl-alt-right", NextTab, None),
            #[cfg(target_os = "macos")]
            KeyBinding::new("cmd-alt-left", PreviousTab, None),
            #[cfg(not(target_os = "macos"))]
            KeyBinding::new("ctrl-alt-left", PreviousTab, None),
            #[cfg(target_os = "macos")]
            KeyBinding::new("cmd-alt-u", FocusEndpoint, None),
            #[cfg(not(target_os = "macos"))]
            KeyBinding::new("ctrl-alt-u", FocusEndpoint, None),
            #[cfg(target_os = "macos")]
            KeyBinding::new("cmd-1", OpenRest, None),
            #[cfg(not(target_os = "macos"))]
            KeyBinding::new("ctrl-1", OpenRest, None),
            #[cfg(target_os = "macos")]
            KeyBinding::new("cmd-2", OpenGraphql, None),
            #[cfg(not(target_os = "macos"))]
            KeyBinding::new("ctrl-2", OpenGraphql, None),
            #[cfg(target_os = "macos")]
            KeyBinding::new("cmd-3", OpenRealtime, None),
            #[cfg(not(target_os = "macos"))]
            KeyBinding::new("ctrl-3", OpenRealtime, None),
            #[cfg(target_os = "macos")]
            KeyBinding::new("cmd-4", OpenNetworkServices, None),
            #[cfg(not(target_os = "macos"))]
            KeyBinding::new("ctrl-4", OpenNetworkServices, None),
            #[cfg(target_os = "macos")]
            KeyBinding::new("cmd-5", OpenIndustrial, None),
            #[cfg(not(target_os = "macos"))]
            KeyBinding::new("ctrl-5", OpenIndustrial, None),
            #[cfg(target_os = "macos")]
            KeyBinding::new("cmd-6", OpenIndustrialServices, None),
            #[cfg(not(target_os = "macos"))]
            KeyBinding::new("ctrl-6", OpenIndustrialServices, None),
            #[cfg(target_os = "macos")]
            KeyBinding::new("cmd-7", OpenSettings, None),
            #[cfg(not(target_os = "macos"))]
            KeyBinding::new("ctrl-7", OpenSettings, None),
        ]);

        cx.spawn(async move |cx| {
            let Ok((session, session_error, session_loaded)) = startup_rx.await else {
                cx.update(|cx| cx.quit());
                return;
            };
            let open_window = cx.update(|cx| {
                crate::gui::i18n::apply(session.settings.language, cx);
                let minimum_size = size(px(1120.), px(720.));
                // Reproduce acceptance viewports without alternate builds or changing
                // normal startup geometry. Overrides require a marked isolated workspace.
                let native_acceptance = std::env::var("RUSTMAN_DEV_NATIVE").as_deref() == Ok("1")
                    && crate::gui::installation::rustman_storage_dir()
                        .is_ok_and(|path| path.join(".rustman-dev-native").is_file());
                let acceptance_size = if native_acceptance {
                    match std::env::var("RUSTMAN_DEV_WINDOW_SIZE").as_deref() {
                        Ok("1440x900") => Some(size(px(1440.), px(900.))),
                        Ok("1120x720") => Some(minimum_size),
                        _ if std::env::var("RUSTMAN_DEV_MINIMUM_WINDOW").as_deref() == Ok("1") => Some(minimum_size),
                        _ => None,
                    }
                } else {
                    None
                };
                let initial_size = acceptance_size.unwrap_or_else(|| size(px(1200.), px(800.)));
                let mut bounds = Bounds::centered(None, initial_size, cx);
                if acceptance_size.is_some() {
                    // Keep the acceptance window at the display edge, where
                    // another centered development window is less likely to cover it.
                    if let Some(display) = cx.primary_display() {
                        bounds.origin = display.visible_bounds().origin;
                    }
                    // Half-point centering can expand AppKit's integral viewport by a pixel.
                    bounds.origin.x = bounds.origin.x.floor();
                    bounds.origin.y = bounds.origin.y.floor();
                }
                let window_options = WindowOptions {
                    focus: !background,
                    show: !background,
                    titlebar: Some(TitleBar::title_bar_options()),
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    window_min_size: Some(minimum_size),
                    ..Default::default()
                };

                let tx_intent = tx_intent.clone();

                let log_path_for_window = Arc::clone(&log_path_for_app);
                log_to_file(&log_path_for_app, "GUI: starting window creation");
                gpui_kit::open_window(window_options, cx, move |window, cx| {
                    log_to_file(&log_path_for_window, "GUI: window opened");
                    if !background {
                        window.activate_window();
                    }
                    window.set_window_title(APP_DISPLAY_NAME);

                    Theme::change(ThemeMode::Dark, Some(window), cx);
                    log_to_file(&log_path_for_window, "GUI: theme applied");

                    let content = catch_unwind(AssertUnwindSafe(|| {
                        let view = cx.new(|cx| {
                            crate::gui::window_diagnostics::install(window, cx);
                            RustmanAppView::new(
                                RustmanAppDependencies {
                                    tx: tx_intent.clone(),
                                    rx_update,
                                    network,
                                    grpc,
                                    coap,
                                    nats,
                                    redis,
                                    local_services,
                                    persisted_session: session,
                                    session_load_error: session_error,
                                    session_loaded,
                                },
                                window,
                                cx,
                            )
                        });
                        let close_view = view.downgrade();
                        window.on_window_should_close(cx, move |_, cx| {
                            let _ = close_view.update(cx, |view, cx| view.request_shutdown(cx));
                            false
                        });
                        let quit_view = view.downgrade();
                        cx.on_action(move |_: &Quit, cx| {
                            let _ = quit_view.update(cx, |view, cx| view.request_shutdown(cx));
                        });
                        log_to_file(&log_path_for_window, "GUI: view created");
                        #[cfg(feature = "acceptance")]
                        {
                            let path = Arc::clone(&log_path_for_window);
                            window.on_next_frame(move |_,_| {
                                let record = serde_json::json!({"workload":"gui_bootstrap_to_first_frame","unit":"us","samples":[native_started.elapsed().as_micros() as u64]});
                                log_to_file(&path,&format!("RUSTMAN_PERF {record}"));
                            });
                        }
                        view.into()
                    }));

                    let content = match content {
                        Ok(content) => content,
                        Err(_) => {
                            if crate::updater::awaiting_confirmation() {
                                cx.defer(|cx| cx.quit());
                            }
                            log_to_file(
                                &log_path_for_window,
                                "GUI: panic while building main view; using fallback",
                            );
                            let fallback = cx.new(|_cx| FallbackView);
                            fallback.into()
                        }
                    };
                    cx.new(|_| WindowContent(content))
                })
            });
            match open_window.await {
                Ok(_) => log_to_file(&log_path_for_app, "GUI: window init complete"),
                Err(err) => {
                    log_to_file(&log_path_for_app, &format!("GUI: failed to open window: {err:?}"));
                    cx.update(|cx| cx.quit());
                }
            }
        })
        .detach();

        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
    });

    log_to_file(&log_path, "GUI: run returned");
    Ok(())
}
