//! Opt-in metadata-only diagnostics; never force frames or change window policy.
use gpui_kit::{Context, Window};
use std::{cell::RefCell, fs::File, io::Write, rc::Rc, time::Instant};

const EVENT_LIMIT: usize = 256;

struct Recorder {
    file: File,
    started: Instant,
    remaining: usize,
}

impl Recorder {
    fn record(&mut self, event: &str, window: &Window) {
        if self.remaining == 0 {
            return;
        }
        self.remaining -= 1;
        let viewport = window.viewport_size();
        let value = serde_json::json!({
            "event": event,
            "elapsed_ms": self.started.elapsed().as_millis(),
            "active": window.is_window_active(),
            "visible": window.is_visible(),
            "viewport": [f32::from(viewport.width), f32::from(viewport.height)],
            "remaining": self.remaining,
        });
        if writeln!(self.file, "RUSTMAN_WINDOW {value}").is_err() {
            self.remaining = 0;
        }
    }
}

fn checkpoint(recorder: &Rc<RefCell<Recorder>>, event: &'static str, window: &Window) {
    if recorder.borrow().remaining == 0 {
        return;
    }
    recorder.borrow_mut().record(event, window);
    let recorder = recorder.clone();
    // A hidden window may not present another frame until it becomes visible.
    // Register one observation, not a timer or a forced-refresh workaround.
    window.on_next_frame(move |window, _| {
        recorder.borrow_mut().record("next_frame", window);
    });
}

pub(super) fn install<T: 'static>(window: &mut Window, cx: &Context<T>) {
    if std::env::var("RUSTMAN_WINDOW_DIAGNOSTICS").as_deref() != Ok("1") {
        return;
    }
    let Ok(path) = crate::gui::installation::gui_log_path() else {
        return;
    };
    let Ok(file) = File::options().create(true).append(true).open(path) else {
        return;
    };
    let recorder = Rc::new(RefCell::new(Recorder {
        file,
        started: Instant::now(),
        remaining: EVENT_LIMIT,
    }));
    checkpoint(&recorder, "installed", window);
    let bounds = recorder.clone();
    cx.observe_window_bounds(window, move |_, window, _| {
        checkpoint(&bounds, "bounds_changed", window);
    })
    .detach();
    let activation = recorder.clone();
    cx.observe_window_activation(window, move |_, window, _| {
        checkpoint(&activation, "activation_changed", window);
    })
    .detach();
    cx.observe_window_visibility(window, move |_, _, window, _| {
        checkpoint(&recorder, "visibility_changed", window);
    })
    .detach();
}
