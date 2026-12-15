//! Opt-in, metadata-only native input/receive measurements using upstream callbacks.
use super::*;
use std::{cell::RefCell, io::Write, rc::Rc, time::Instant};

const SAMPLE_LIMIT: usize = 128;

struct Recorder {
    file: std::fs::File,
    remaining: usize,
    pending: bool,
}

pub(super) fn install(window: &Window, cx: &mut Context<RustmanAppView>) {
    if std::env::var("RUSTMAN_DEV_NATIVE").as_deref() != Ok("1")
        || std::env::var("RUSTMAN_INPUT_DIAGNOSTICS").as_deref() != Ok("1")
    {
        return;
    }
    let Ok(path) = crate::gui::installation::gui_log_path() else {
        return;
    };
    let Ok(file) = std::fs::File::options()
        .create(true)
        .append(true)
        .open(path)
    else {
        return;
    };
    let recorder = Rc::new(RefCell::new(Recorder {
        file,
        remaining: SAMPLE_LIMIT,
        pending: false,
    }));
    let handle = window.window_handle();
    let view = cx.entity().downgrade();
    // Observe dispatch without consuming keys, copying their contents or forcing frames.
    cx.intercept_keystrokes(move |_, window, cx| {
        if window.window_handle() != handle {
            return;
        }
        {
            let mut recorder = recorder.as_ref().borrow_mut();
            if recorder.remaining == 0 || recorder.pending {
                return;
            }
            recorder.remaining -= 1;
            recorder.pending = true;
        }
        let start = Instant::now();
        let before = view.update(cx, |this, _| {
            (
                format!("{:?}", this.active_module),
                this.realtime.tcp.receive_diagnostics(),
            )
        });
        let view = view.clone();
        let recorder = recorder.clone();
        window.on_next_frame(move |window, cx| {
            let elapsed = start.elapsed().as_micros() as u64;
            let after = view.update(cx, |this, _| {
                (
                    format!("{:?}", this.active_module),
                    this.realtime.tcp.receive_diagnostics(),
                )
            });
            let mut recorder = recorder.as_ref().borrow_mut();
            recorder.pending = false;
            let (
                Ok((module_before, (rx_before, _, _))),
                Ok((module_after, (rx_after, rows, bytes))),
            ) = (before, after)
            else {
                return;
            };
            let viewport = window.viewport_size();
            let record = serde_json::json!({
                "measurement": "input_dispatch_to_next_frame",
                "elapsed_us": elapsed,
                "module_before": module_before,
                "module_after": module_after,
                "tcp_rx_before": rx_before,
                "tcp_rx_after": rx_after,
                "tcp_retained_rows": rows,
                "tcp_retained_bytes": bytes,
                "viewport": [f32::from(viewport.width), f32::from(viewport.height)],
            });
            if writeln!(recorder.file, "RUSTMAN_INPUT {record}").is_err() {
                recorder.remaining = 0;
            }
        });
    })
    .detach();
}
