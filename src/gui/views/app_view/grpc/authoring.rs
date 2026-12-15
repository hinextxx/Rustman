use super::*;
use gpui_kit::component::WindowExt;

impl GrpcWorkspace {
    pub(super) fn show_message_guidance(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.method.read(cx).selected_value() else { return; };
        let details = match self.service.describe(&self.schema, path) {
            Ok(details) => details,
            Err(error) => { self.status = error.user_message(); cx.notify(); return; }
        };
        let mut text = format!("Input type: {}\n\n", details.input_type);
        for field in details.fields.iter().filter(|field| !field.response) {
            text.push_str(&format!("{} | {} | {}\n", field.path, field.field_type, field.cardinality));
        }
        if details.truncated { text.push_str("\nDescriptor projection is truncated (128 fields per direction, 256 total / depth 8).\n"); }
        let preview = super::super::markdown_code_block("text", &text);
        let token = uuid::Uuid::new_v4();
        window.open_dialog(cx, move |dialog, window, _| {
            let layout = super::super::ui_layout::DialogLayout::new(window.viewport_size(), px(820.));
            layout.frame(dialog).title(tr("Message field guide"))
                .child(tr("Enum names are listed in brackets (first 12). For each oneof group, set at most one member in that containing message; remove the old member explicitly before choosing another. Optional presence is distinct from a default scalar. Lists, maps and recursive/well-known messages require their protobuf JSON form. Validate checks the loaded descriptors, never endpoint compatibility; this frozen guide does not change or send your message."))
                .child(layout.pane(px(320.)).child(gpui_kit::component::text::TextView::markdown(
                    ElementId::Name(format!("grpc-message-guide-{token}").into()), preview.clone()).selectable(true).scrollable(true)))
        });
    }

    pub(super) fn validate_draft_message(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.method.read(cx).selected_value() else { return; };
        self.status = match self.service.validate_message(&self.schema, path, self.message.read(cx).value().as_ref()) {
            Ok(()) => "Literal message matches loaded descriptors; endpoint compatibility is unverified. Nothing was sent.".into(),
            Err(error) => error.user_message(),
        };
        cx.notify();
    }

    pub(super) fn insert_template_field(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy { return; }
        let Some(path) = self.method.read(cx).selected_value().cloned() else { return; };
        let template = match self.service.template(&self.schema, &path) {
            Ok(template) => template,
            Err(error) => { self.status = error.user_message(); cx.notify(); return; }
        };
        let fields = match serde_json::from_str::<serde_json::Value>(&template) {
            Ok(serde_json::Value::Object(fields)) if !fields.is_empty() => fields.keys().cloned().collect::<Vec<_>>(),
            _ => { self.status = "No top-level object fields in this template; edit the message directly".into(); cx.notify(); return; }
        };
        let selection = cx.new(|cx| SelectState::new(SearchableVec::new(fields), Some(IndexPath::default()), window, cx).searchable(true));
        let original = self.message.read(cx).value().to_string();
        let schema = self.schema.clone();
        let id = self.id.clone();
        let owner = cx.entity();
        window.open_dialog(cx, move |dialog, window, _| {
            let layout = super::super::ui_layout::DialogLayout::new(window.viewport_size(), px(640.));
            let owner = owner.clone(); let selection_action = selection.clone(); let original = original.clone(); let template = template.clone(); let schema = schema.clone(); let id = id.clone(); let path = path.clone();
            layout.frame(dialog).title(tr("Insert absent message field"))
                .child(tr("Insert one top-level field from the descriptor template. Existing bytes and values are preserved. No overwrite, Call or automatic variable substitution. Oneof and unsupported recursive/well-known-type fields require direct editing."))
                .child(Select::new(&selection).w_full())
                .child(Button::new("grpc-insert-field").primary().label(tr("Insert field")).on_click(move |_, window, cx| owner.update(cx, |this, cx| {
                    if this.busy || this.id != id || this.schema != schema || this.method.read(cx).selected_value() != Some(&path) || this.message.read(cx).value().as_ref() != original {
                        this.status = "Message, request or schema changed; reopen insertion".into(); cx.notify(); return;
                    }
                    let Some(field) = selection_action.read(cx).selected_value() else { return; };
                    let result = rustman_application::schema_authoring::insert_json_field(&original, &template, field)
                        .map_err(str::to_string)
                        .and_then(|next| this.service.validate_message(&schema, &path, &next).map(|_| next).map_err(|e| e.user_message()));
                    match result {
                        Ok(next) => {
                            this.message.update(cx, |input, cx| input.set_value(next, window, cx));
                            this.schedule_edit(cx); this.tab = 0;
                            this.status = "Field inserted; existing values preserved. Nothing was sent.".into();
                            window.close_dialog(cx);
                        }
                        Err(error) => this.status = error,
                    }
                    cx.notify();
                })))
        });
    }
}
