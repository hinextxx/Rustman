//! File results belong to one local CoAP editor generation, never a live operation.
use super::*;

pub(in crate::gui::views::app_view) struct LoadPayload;
impl EventEmitter<LoadPayload> for CoapWorkspace {}

#[derive(Clone, PartialEq, Eq)]
pub(in crate::gui::views::app_view) struct FileTarget {
    id: Option<String>,
    generation: u64,
    pub encoding: PayloadEncoding,
    original: String,
}

impl CoapWorkspace {
    pub(in crate::gui::views::app_view) fn begin_payload_file(
        &mut self,
        cx: &App,
    ) -> Option<FileTarget> {
        if self.busy() || self.pending.is_some() {
            return None;
        }
        self.payload_file_generation = self.payload_file_generation.wrapping_add(1);
        Some(self.payload_file_target(cx))
    }

    fn payload_file_target(&self, cx: &App) -> FileTarget {
        FileTarget {
            id: self.id.clone(),
            generation: self.payload_file_generation,
            encoding: self.encoding_mode,
            original: self.payload.read(cx).value().to_string(),
        }
    }

    pub(in crate::gui::views::app_view) fn accepts_payload_file(
        &self,
        target: &FileTarget,
        cx: &App,
    ) -> bool {
        !self.busy() && self.pending.is_none() && self.payload_file_target(cx) == *target
    }

    pub(in crate::gui::views::app_view) fn apply_payload_file(
        &mut self,
        target: &FileTarget,
        input: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.accepts_payload_file(target, cx) {
            return false;
        }
        self.payload_file_generation = self.payload_file_generation.wrapping_add(1);
        self.payload
            .update(cx, |state, cx| state.set_value(input, window, cx));
        self.status = "Payload file loaded; not sent or saved".into();
        cx.notify();
        true
    }
}
