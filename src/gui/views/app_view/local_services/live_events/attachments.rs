//! Atomic bounded attachment loading; source paths are not retained.
use super::*;

impl EventComposer {
    pub(super) fn load_attachments(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.loading || self.pending || !self.valid(cx) { return; }
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        let original = self.attachments.clone();
        let handle = window.window_handle();
        self.loading = true;
        self.status = "Choose attachments; nothing will be emitted.".into();
        let picker = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: true,
            prompt: Some("Attach service files (8 files, 256 KiB total)".into()) });
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = match picker.await {
                Ok(Ok(Some(paths))) => cx.background_executor().spawn(async move {
                    if original.len().saturating_add(paths.len()) > 8 { return Err("Choose at most 8 attachments".into()); }
                    let mut attachments = original;
                    for path in paths {
                        let name = path.file_name().and_then(|name| name.to_str())
                            .ok_or("Attachment needs a UTF-8 filename")?.to_string();
                        attachments.push(BinaryAttachment { name, bytes: payloads::read_file(&path)? });
                        payloads::validate_attachments(&attachments)?;
                    }
                    Ok::<_, String>(Some(attachments))
                }).await,
                Ok(Ok(None)) => Ok(None),
                _ => Err("Could not select attachments".into()),
            };
            let _ = cx.update_window(handle, |_, window, cx| this.update(cx, |this, cx| {
                this.loading = false;
                if !this.valid(cx) || this.pending || this.generation != generation {
                    this.status = "Target changed; attachments were not applied.".into();
                } else {
                    match result {
                        Ok(Some(attachments)) => {
                            this.attachments = attachments;
                            this.generation = this.generation.wrapping_add(1);
                            this.status = "Attachments loaded; nothing emitted or saved.".into();
                        }
                        Ok(None) => this.status = "File selection canceled; attachments unchanged.".into(),
                        Err(error) => this.status = format!("Attachments not loaded: {error}"),
                    }
                }
                window.focus(&this.message.read(cx).focus_handle(cx), cx);
                cx.notify();
            }));
        }).detach();
    }
}
