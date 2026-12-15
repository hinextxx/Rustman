//! Native file callbacks target one composer and one exact editor generation.
use super::*;

impl EventComposer {
    pub(super) fn load_payload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.loading || self.pending || !self.valid(cx) { return; }
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        let frame = self.frame;
        let encoding = self.encoding;
        let original = self.message.read(cx).value().to_string();
        let handle = window.window_handle();
        self.loading = true;
        self.status = "Choose a payload file; nothing will be sent.".into();
        let picker = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false,
            prompt: Some("Load service payload (max 16 KiB)".into()) });
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = match picker.await {
                Ok(Ok(Some(paths))) => {
                    cx.background_executor().spawn(async move {
                        let path = paths.first().ok_or("No file selected")?;
                        let input = payloads::read_file_with_limit(path, rustman_application::simulator::MAX_LIVE_MESSAGE_BYTES)
                            .and_then(|bytes| payloads::file_input(encoding, bytes))?;
                        policy::websocket(frame, encoding, &input)?;
                        Ok::<_, String>(Some(input))
                    }).await
                }
                Ok(Ok(None)) => Ok(None),
                _ => Err("Could not select a payload file".into()),
            };
            let _ = cx.update_window(handle, |_, window, cx| this.update(cx, |this, cx| {
                this.loading = false;
                if !this.valid(cx) || this.pending || this.generation != generation
                    || this.frame != frame || this.encoding != encoding || this.message.read(cx).value() != original.as_str() {
                    this.status = "Target changed; file was not applied.".into();
                } else {
                    match result {
                        Ok(Some(input)) => {
                            this.generation = this.generation.wrapping_add(1);
                            this.message.update(cx, |state, cx| state.set_value(input, window, cx));
                            this.status = "Payload file loaded; nothing sent or saved.".into();
                        }
                        Ok(None) => this.status = "File selection canceled; payload unchanged.".into(),
                        Err(error) => this.status = format!("File not loaded: {error}"),
                    }
                }
                window.focus(&this.message.read(cx).focus_handle(cx), cx);
                cx.notify();
            }));
        }).detach();
    }
}
