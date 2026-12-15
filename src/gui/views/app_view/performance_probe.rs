//! Acceptance-only frame measurements. No network, draft edits or saved navigation.
use super::*;
use std::{
    io::Write,
    sync::atomic::{AtomicBool, Ordering},
    time::Instant,
};

static RUNNING: AtomicBool = AtomicBool::new(false);
const MODULES: [AppModule; 8] = [
    AppModule::Rest,
    AppModule::Graphql,
    AppModule::Grpc,
    AppModule::Realtime,
    AppModule::NetworkServices,
    AppModule::Industrial,
    AppModule::IndustrialServices,
    AppModule::Settings,
];
struct Probe {
    original: AppModule,
    samples: [Vec<u64>; 8],
    index: usize,
}
impl Drop for Probe {
    fn drop(&mut self) {
        RUNNING.store(false, Ordering::Release);
    }
}
impl Probe {
    fn schedule(
        mut self,
        this: &mut RustmanAppView,
        window: &mut Window,
        cx: &mut Context<RustmanAppView>,
    ) {
        let index = self.index % MODULES.len();
        let module = MODULES[index];
        this.active_module = module;
        let start = Instant::now();
        let view = cx.entity().downgrade();
        window.on_next_frame(move |window,cx| {
            let _ = view.update(cx, |this,cx| {
                if this.active_module != module {
                    this.set_local_toast_message("Frame measurement canceled by navigation",cx);
                    return;
                }
                self.samples[index].push(start.elapsed().as_micros() as u64);
                self.index += 1;
                if self.index < MODULES.len()*31 {
                    self.schedule(this,window,cx);
                } else {
                    this.active_module = self.original;
                    let result = (|| -> Result<(),String> {
                        let path = crate::gui::installation::gui_log_path()?;
                        let mut log = std::fs::OpenOptions::new().create(true).append(true).open(path).map_err(|e|e.to_string())?;
                        for (index,samples) in self.samples.iter_mut().enumerate() {
                            let first = samples.remove(0);
                            let record = serde_json::json!({"workload":format!("native_module_frame_{:?}",MODULES[index]),"unit":"us","samples":samples,"first_frame_us":first,"viewport":[f32::from(window.viewport_size().width),f32::from(window.viewport_size().height)]});
                            writeln!(log,"RUSTMAN_PERF {record}").map_err(|e|e.to_string())?;
                        }
                        Ok(())
                    })();
                    this.set_local_toast_message(if result.is_ok() { "Measured 30 frames per module; timings recorded in the isolated GUI log" } else { "Could not write frame measurement evidence" },cx);
                }
            });
        });
        // Input/post-frame callbacks have no rendered-view stack. Invalidate the
        // entity instead of calling the paint-only request_animation_frame API.
        cx.notify();
    }
}
impl RustmanAppView {
    pub(super) fn measure_native_frames(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.snapshot.status.is_busy
            || self.workspaces.recovery
            || self.runner.as_ref().is_some_and(|r| r.active)
        {
            self.set_local_toast_message(
                "Measure an idle request workspace; close the Runner tab first",
                cx,
            );
            return;
        }
        if RUNNING.swap(true, Ordering::AcqRel) {
            return;
        }
        Probe {
            original: self.active_module,
            samples: Default::default(),
            index: 0,
        }
        .schedule(self, window, cx);
    }
}
