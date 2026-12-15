use super::*;
use gpui_kit::component::text::TextView;

impl CustomEditor {
    pub(super) fn import_descriptor(&mut self, cx: &mut Context<Self>) {
        if self.pending || !self.valid(cx) {
            return;
        }
        self.pending = true;
        self.confirm_builtin = false;
        self.status =
            "Choose one binary FileDescriptorSet, including dependencies (256 KiB max)...".into();
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Import compiled FileDescriptorSet".into()),
        });
        let service = self.schema_service.clone();
        cx.spawn(async move |this, cx| {
            let result = match picker.await {
                Ok(Ok(Some(paths))) if paths.len() == 1 => cx.background_executor().spawn(async move {
                    let bytes = rustman_application::payloads::read_file_with_limit(&paths[0],
                        rustman_application::protocol::grpc::MAX_GRPC_SCHEMA_BYTES)?;
                    service.inspect(&bytes).map(Some).map_err(|error| error.user_message())
                }).await,
                Ok(Ok(None)) => Ok(None),
                _ => Err("Select one readable descriptor set".into()),
            };
            let _ = this.update(cx, |this, cx| {
                this.pending = false;
                this.status = if !this.valid(cx) { "Owner changed; descriptor import discarded.".into() }
                    else { match result {
                        Ok(Some(schema)) => { this.schema = schema; this.choices_dirty = true;
                            "Descriptor set imported. Select a supported method; response input is retained, not applied or executed.".into() }
                        Ok(None) => "Descriptor import canceled; input unchanged.".into(),
                        Err(error) => error,
                    } };
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
    pub(super) fn output_guide(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending || !self.valid(cx) {
            return;
        }
        let Some(method) = self.method.read(cx).selected_value() else {
            return;
        };
        let details = match self.schema_service.describe(&self.schema, method) {
            Ok(details) => details,
            Err(error) => {
                self.status = error.user_message();
                cx.notify();
                return;
            }
        };
        let mut text = format!("Method: {method}\nOutput type: {}\n\n", details.output_type);
        for field in details.fields.iter().filter(|field| field.response) {
            text.push_str(&format!(
                "{} | {} | {}\n",
                field.path, field.field_type, field.cardinality
            ));
        }
        if details.truncated {
            text.push_str("\nProjection limited to 128 fields per direction (256 total) and depth 8. Recursive references are not expanded.\n");
        }
        let content = markdown_code_block("text", &text);
        let token = uuid::Uuid::new_v4();
        window.open_dialog(cx, move |dialog, window, _| {
            let layout = ui_layout::DialogLayout::new(window.viewport_size(), px(800.));
            layout.frame(dialog).title(tr("Service output fields"))
                .child("Read-only loaded descriptor guide. Supply one output object for unary or an array for a finite stream. Use protobuf JSON: 64-bit integers as strings, bytes as base64, and at most one field per oneof. Validate checks every message against the output type without applying or starting a service.")
                .child(layout.pane(px(300.)).child(TextView::markdown(
                    ElementId::Name(format!("service-output-guide-{token}").into()), content.clone()).selectable(true).scrollable(true)))
        });
    }
}
