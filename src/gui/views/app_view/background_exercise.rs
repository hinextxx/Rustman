//! Fixed integration exercise in a disposable, hidden macOS development window.
use super::*;
use gpui_kit::component::WindowExt as _;
use std::{fs, io::Write, time::Instant};

pub(super) fn install(window: &Window, cx: &mut Context<RustmanAppView>) {
    if !crate::gui::relaunch::background_development() {
        return;
    }
    let Ok(token) = std::env::var("RUSTMAN_BACKGROUND_CYCLE") else {
        return;
    };
    let Some(cycle) = token.parse::<u8>().ok().filter(|c| (1..=4).contains(c)) else {
        cx.quit();
        return;
    };
    let Some(workspace) = crate::gui::installation::rustman_storage_dir()
        .ok()
        .and_then(|path| path.canonicalize().ok())
    else {
        cx.quit();
        return;
    };
    let marker = workspace.join(".background-exercise");
    if !fs::symlink_metadata(&marker).is_ok_and(|m| m.is_file())
        || fs::read_to_string(&marker).as_deref().ok()
            != Some("Rustman disposable background exercise")
    {
        cx.quit();
        return;
    }
    let Ok(mut log) = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(workspace.join(format!("../cycle-{cycle}.log")))
    else {
        cx.quit();
        return;
    };
    let handle = window.window_handle();
    let redis_marker = workspace.join(".background-redis");
    let redis_check = cycle == 4
        && fs::symlink_metadata(&redis_marker).is_ok_and(|m| m.is_file())
        && fs::read_to_string(redis_marker).as_deref().ok() == Some("Redis dialog only");
    let final_step = if redis_check {
        7
    } else if cycle == 4 {
        3
    } else {
        21
    };
    let start = Instant::now();
    cx.spawn(async move |view, cx| {
        let mut step = 0;
        let mut last = Instant::now();
        loop {
            cx.background_executor()
                .timer(Duration::from_millis(100))
                .await;
            let tick = Instant::now();
            let mut received = 0;
            let mut frames = 0;
            let outcome = handle
                .update(cx, |_, window, cx| {
                    if cx.windows().as_slice() != [handle]
                        || window.window_handle() != handle
                        || window.is_window_active()
                        || window.has_active_dialog(cx) != (redis_check && (4..=6).contains(&step))
                    {
                        return Err("window");
                    }
                    if start.elapsed() > Duration::from_secs(25) {
                        return Err("deadline");
                    }
                    let result = view
                        .update(cx, |this, cx| {
                            if this.window_handle != handle {
                                return Err("view");
                            }
                            if !this.has_applied_snapshot || !this.workspaces.ready_for_update() {
                                return Ok(false);
                            }
                            if this
                                .workspaces
                                .identity()
                                .is_none_or(|(_, path)| path != workspace)
                            {
                                return Err("workspace");
                            }
                            if step == final_step && last.elapsed() < Duration::from_millis(850) {
                                return Ok(false);
                            }
                            let (rx, rows, retained) = this.realtime.tcp.receive_diagnostics();
                            received = rx;
                            if this.realtime.udp.receive_diagnostics().0 != 0
                                || rx > 4800
                                || rows > 256
                                || retained > 2 * 1024 * 1024
                            {
                                return Err("traffic");
                            }
                            if cycle < 4 {
                                if step >= 6 {
                                    frames = this.check_frame_ownership(cycle)?;
                                }
                                let wait = match step {
                                    2 => this.realtime.tcp.request_id.is_none(),
                                    4 => this.realtime.tcp.state != ConnectionState::Connected,
                                    5 => {
                                        !this.active_request().is_websocket()
                                            || this
                                                .view
                                                .requests
                                                .iter()
                                                .filter(|r| r.is_websocket())
                                                .count()
                                                < cycle as usize
                                    }
                                    6 => this.active_request().url != websocket_url()?,
                                    7 => rx == 0 || frames == 0,
                                    19 => {
                                        rx < 4800
                                            || frames < 600
                                            || this.realtime.tcp.state
                                                != ConnectionState::Disconnected
                                            || this.view.requests.iter().any(|r| r.ws_is_connected)
                                    }
                                    _ => false,
                                };
                                if wait {
                                    return Ok(false);
                                }
                            }
                            if redis_check && (3..=7).contains(&step) {
                                this.redis.update(cx, |editor, cx| {
                                    editor.exercise_security(step, window, cx)
                                })?;
                                if step != final_step {
                                    return Ok(true);
                                }
                                this.background_step(21, cycle, window, cx)?;
                            } else {
                                this.background_step(step, cycle, window, cx)?;
                            }
                            Ok(true)
                        })
                        .map_err(|_| "closed")??;
                    if result && step < final_step {
                        // A hidden window has no display link. Lay out the real view locally.
                        window.draw(cx).clear(cx);
                    }
                    Ok(result)
                })
                .unwrap_or(Err("lost"));
            if !matches!(outcome, Ok(false)) {
                let _ = writeln!(
                    log,
                    "{} {} {step} {} {} {received} {frames}",
                    std::process::id(),
                    handle.window_id().as_u64(),
                    outcome.err().unwrap_or("ok"),
                    tick.elapsed().as_micros()
                );
            }
            match outcome {
                Ok(false) => continue,
                Ok(true) => {
                    if step == final_step {
                        break;
                    }
                    step += 1;
                    last = Instant::now();
                }
                Err(_) => {
                    cx.update(|cx| cx.quit());
                    break;
                }
            }
        }
    })
    .detach();
}

fn peer_address(key: &str) -> Result<String, &'static str> {
    let port = std::env::var(key)
        .ok()
        .and_then(|value| value.parse::<u16>().ok())
        .filter(|port| *port >= 1024)
        .ok_or("port")?;
    Ok(format!("127.0.0.1:{port}"))
}

fn websocket_url() -> Result<String, &'static str> {
    Ok(format!(
        "ws://{}/",
        peer_address("RUSTMAN_BACKGROUND_WS_PORT")?
    ))
}

impl RustmanAppView {
    fn check_frame_ownership(&self, cycle: u8) -> Result<usize, &'static str> {
        let url = websocket_url()?;
        let mut count = 0;
        for request in &self.view.requests {
            for row in request
                .ws_messages
                .iter()
                .filter(|row| row.sender == "Server")
            {
                if request.url != url || request.id != self.rest.active_request_id {
                    return Err("frame-owner");
                }
                if row.frame_type == "close" && count == 600 {
                    continue;
                }
                if row.frame_type != "text" || row.content != format!("scope-{cycle}/{count}") {
                    return Err("frame-sequence");
                }
                count += 1;
            }
        }
        Ok(count)
    }

    fn background_step(
        &mut self,
        step: u8,
        cycle: u8,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let field = self.local_services.profile_name_inputs[&SimulatorKind::Http].clone();
        let draft = |n| format!("Local exercise {n} / 測試 / Grüße");
        match step {
            0 => {
                if cycle > 1
                    && (field.read(cx).value().as_ref() != draft(cycle - 1)
                        || self.settings.expand_navigation != cycle.is_multiple_of(2))
                {
                    return Err("restore");
                }
                self.set_module(AppModule::Settings, cx);
            }
            1 => {
                if self.active_module != AppModule::Settings {
                    return Err("settings");
                }
                if cycle < 4 {
                    self.apply_navigation_setting(
                        settings::SettingsToggleAction::ExpandNavigation,
                        !cycle.is_multiple_of(2),
                        cx,
                    );
                    self.set_module(AppModule::Realtime, cx);
                    self.set_realtime_mode(RealtimeMode::Tcp, cx);
                } else {
                    self.set_module(AppModule::NetworkServices, cx);
                }
            }
            2 if cycle == 4 => {
                if self.active_module != AppModule::NetworkServices {
                    return Err("editor");
                }
            }
            2 => {
                let address = peer_address("RUSTMAN_BACKGROUND_PORT")?;
                self.realtime
                    .tcp
                    .address
                    .update(cx, |input, cx| input.set_value(address, window, cx));
                self.socket_input_changed(false, cx);
            }
            3 if cycle < 4 => {
                if self.realtime.tcp.address.read(cx).value().as_ref()
                    != peer_address("RUSTMAN_BACKGROUND_PORT")?
                {
                    return Err("address");
                }
                self.toggle_socket(false, cx);
            }
            4 => {
                self.set_realtime_mode(RealtimeMode::WebSocket, cx);
                self.queue_gui_intent(GuiIntent::CreateWebSocketRequest, cx);
            }
            5 => {
                let url = websocket_url()?;
                self.realtime
                    .websocket_url_input
                    .update(cx, |input, cx| input.set_value(url.clone(), window, cx));
                self.queue_gui_intent(
                    GuiIntent::SetRequestUrl {
                        request_id: self.rest.active_request_id.clone(),
                        url,
                    },
                    cx,
                );
            }
            6 => self.toggle_active_websocket_connection(cx),
            7 => self.set_module(AppModule::NetworkServices, cx),
            8..=18 => {
                if self.active_module != AppModule::NetworkServices
                    || self.realtime.tcp.state != ConnectionState::Connected
                {
                    return Err("editor");
                }
                let mut value = draft(cycle);
                if step < 18 {
                    value.push_str(&format!(" {step}"));
                }
                field.update(cx, |input, cx| input.set_value(value, window, cx));
            }
            19 => self.set_module(AppModule::Realtime, cx),
            20 => {
                if self.active_module != AppModule::Realtime || self.realtime.tcp.logs.is_empty() {
                    return Err("history");
                }
                self.set_module(AppModule::NetworkServices, cx);
            }
            _ => {
                if field.read(cx).value().as_ref() != draft(cycle.min(3)) {
                    return Err("draft");
                }
                self.request_shutdown(cx);
                if !self.shutdown_pending {
                    return Err("shutdown");
                }
            }
        }
        Ok(())
    }
}
