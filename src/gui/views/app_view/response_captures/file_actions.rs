use super::*;

impl RustmanAppView {
    pub(super) fn prompt_capture_export(
        &mut self,
        state: &Entity<CaptureState>,
        capture: Arc<ResponseCapture>,
        cx: &mut Context<Self>,
    ) {
        let data = state.read(cx);
        let identity = data.workspace.clone();
        if data.busy
            || self.workspaces.identity().as_ref() != Some(&identity)
            || self.workspaces.frozen
        {
            self.set_local_error_message(
                "Workspace changed or operation pending; reopen captures",
                cx,
            );
            return;
        }
        let picker = cx.prompt_for_new_path(
            &common::default_dialog_directory(),
            Some(&format!("rustman-response-{}.json", capture.metadata.id)),
        );
        state.update(cx, |state, cx| {
            state.busy = true;
            state.error = None;
            cx.notify();
        });
        let state = state.clone();
        cx.spawn(async move |this, cx| {
            let path = match picker.await {
                Ok(Ok(path)) => Ok(path),
                _ => Err("Could not choose a capture export destination".to_string()),
            };
            let result = match path {
                Ok(Some(path)) => {
                    let current = this.update(cx, |view, _| view.workspaces.identity().as_ref() == Some(&identity) && !view.workspaces.frozen).unwrap_or(false);
                    if !current { Err("Workspace changed; capture export was not admitted".into()) }
                    else { cx.background_executor().spawn(async move {
                        let content = rustman_application::response_captures::encode_capture_file(&capture).map_err(|error| error.to_string())?;
                        crate::gui::export::write_new_export_bytes(&path, &content)?;
                        Ok("Capture exported to a new private plaintext file".to_owned())
                    }).await }
                }
                Ok(None) => Ok("Capture export canceled; no file written".into()),
                Err(error) => Err(error),
            };
            let _ = this.update(cx, |view, cx| {
                state.update(cx, |state, cx| {
                    state.busy = false;
                    if let Err(error) = &result { state.error = Some(format!("{error}. Existing files are never replaced; inspect the destination before retrying.")); }
                    cx.notify();
                });
                match result { Ok(message) => view.set_local_toast_message(message, cx), Err(error) => view.set_local_error_message(error, cx) }
            });
        }).detach();
        cx.notify();
    }
}
