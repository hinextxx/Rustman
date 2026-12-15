//! File references stay in drafts; metadata inspection never reads body contents.
use super::*;

impl RustmanAppView {
    fn rest_file_target_matches(
        &self,
        request: &str,
        path: &str,
        generation: u64,
        cx: &Context<Self>,
    ) -> bool {
        !self.shutdown_pending
            && !self.workspaces.frozen
            && self.rest.active_request_id == request
            && self.rest.file_generation == generation
            && self
                .rest
                .body_type_select
                .read(cx)
                .selected_value()
                .copied()
                == Some("File")
            && self.rest.body_input.read(cx).value().as_ref() == path
    }

    pub(in crate::gui::views::app_view) fn prompt_for_rest_body_file(
        &mut self,
        cx: &mut Context<Self>,
    ) {
        let request = self.rest.active_request_id.clone();
        let path = self.rest.body_input.read(cx).value().to_string();
        let workspace = self.workspaces.identity();
        self.rest.file_generation = self.rest.file_generation.wrapping_add(1);
        let generation = self.rest.file_generation;
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Choose request body file (reference only)".into()),
        });
        cx.spawn(async move |this, cx| {
            let result = picker.await;
            let _ = this.update(cx, |this, cx| {
                this.restore_workspace_focus(cx);
                if this.workspaces.identity() != workspace
                    || !this.rest_file_target_matches(&request, &path, generation, cx)
                {
                    this.set_local_toast_message(
                        "File target changed; selection was not applied",
                        cx,
                    );
                    return;
                }
                match result {
                    Ok(Ok(Some(paths))) => {
                        let Some(path) = paths
                            .first()
                            .and_then(|path| path.to_str())
                            .map(str::to_owned)
                        else {
                            this.set_local_error_message("Select a file with a UTF-8 path", cx);
                            return;
                        };
                        let input = this.rest.body_input.clone();
                        let _ = cx.update_window(this.window_handle, |_, window, app| {
                            input
                                .update(app, |state, cx| state.set_value(path.clone(), window, cx));
                        });
                        this.queue_gui_intent(
                            GuiIntent::SetRequestBody {
                                request_id: request,
                                body: RequestBodyItem::File(path),
                            },
                            cx,
                        );
                        this.inspect_rest_file(cx);
                    }
                    Ok(Ok(None)) => this.set_local_toast_message("File selection cancelled", cx),
                    _ => this.set_local_error_message("Could not select the request file", cx),
                }
            });
        })
        .detach();
    }

    pub(in crate::gui::views::app_view) fn inspect_rest_file(&mut self, cx: &mut Context<Self>) {
        let request = self.rest.active_request_id.clone();
        let path = self.rest.body_input.read(cx).value().to_string();
        if path.contains("{{") {
            self.set_local_toast_message(
                "Templated file paths are resolved and checked during Send",
                cx,
            );
            return;
        }
        let workspace = self.workspaces.identity();
        self.rest.file_generation = self.rest.file_generation.wrapping_add(1);
        let generation = self.rest.file_generation;
        self.rest.file_status = Some((
            request.clone(),
            path.clone(),
            "Checking file metadata...".into(),
        ));
        cx.notify();
        cx.spawn(async move |this, cx| {
            let file = path.clone();
            let result = cx
                .background_executor()
                .spawn(async move {
                    crate::gui::native_controller::inspect_request_file(&file)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.workspaces.identity() != workspace
                    || !this.rest_file_target_matches(&request, &path, generation, cx)
                {
                    return;
                }
                let message = match result {
                    Ok(bytes) => {
                        format!("{bytes} bytes on disk; contents are checked again on Send")
                    }
                    Err(error) => error.to_string(),
                };
                this.rest.file_status = Some((request, path, message));
                cx.notify();
            });
        })
        .detach();
    }

    pub(in crate::gui::views::app_view) fn rest_file_status(&self, cx: &Context<Self>) -> String {
        self.rest
            .file_status
            .as_ref()
            .filter(|(request, path, _)| {
                request == &self.rest.active_request_id
                    && path == self.rest.body_input.read(cx).value().as_ref()
            })
            .map(|(_, _, message)| message.clone())
            .unwrap_or_else(|| {
                "File reference only; archives do not embed files. Send reads up to 32 MiB.".into()
            })
    }
}
