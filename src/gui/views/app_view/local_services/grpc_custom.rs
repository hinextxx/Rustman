//! Staged, owner-fenced service editing; importing/validating never starts a listener.
use super::*;
mod schema;
use gpui_kit::component::{
    Disableable, WindowExt,
    dialog::DialogFooter,
    input::{Editor, EditorState, Input, InputEvent},
    select::Select,
};
use rustman_application::{
    grpc::GrpcService, protocol::grpc::GrpcSchema, simulator::{GrpcCustomConfig, GrpcCustomResponse},
    simulators::{LocalSimulators, grpc_authoring},
};

struct CustomEditor {
    owner: WeakEntity<RustmanAppView>,
    target: Entity<InputState>,
    workspace: Option<(rustman_application::domain::WorkspaceId, std::path::PathBuf)>,
    original: String,
    changed: bool,
    schema_service: GrpcService,
    controller: LocalSimulators,
    schema: GrpcSchema,
    method: Entity<SelectState<SearchableVec<String>>>,
    response: Entity<EditorState>,
    interval: Entity<InputState>,
    terminal: Entity<SelectState<SearchableVec<&'static str>>>,
    confirm_builtin: bool,
    metadata: Entity<EditorState>,
    pending: bool,
    status: String,
    choices_dirty: bool,
}
impl CustomEditor {
    fn valid(&self, cx: &App) -> bool {
        !self.changed
            && self.owner.upgrade().is_some_and(|owner| {
                let owner = owner.read(cx);
                owner.workspaces.identity() == self.workspace
                    && !owner.workspaces.frozen
                    && !owner.shutdown_pending
                    && !owner.local_services.pending.contains(&SimulatorKind::Grpc)
                    && !owner
                        .local_services
                        .instances
                        .get(&SimulatorKind::Grpc)
                        .is_some_and(|i| i.state == SimulatorState::Ready)
                    && self.target.read(cx).value().as_ref() == self.original
            })
    }
    fn import(&mut self, cx: &mut Context<Self>) {
        if self.pending || !self.valid(cx) {
            return;
        }
        self.pending = true;
        self.confirm_builtin = false;
        self.status = "Choose proto files and their dependencies...".into();
        cx.notify();
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Import service .proto files (select dependencies too)".into()),
        });
        let service = self.schema_service.clone();
        cx.spawn(async move |this, cx| {
            let result = match paths.await {
                Ok(Ok(Some(paths))) => {
                    match cx.background_executor().spawn(async move { crate::gui::proto_files::read_proto_files(paths) }).await {
                        Ok(files) => service.import(files).await.map(Some).map_err(|e| e.user_message()),
                        Err(e) => Err(e),
                    }
                },
                Ok(Ok(None)) => Ok(None),
                _ => Err("File selection failed".into()),
            };
            let _ = this.update(cx, |this, cx| {
                this.pending = false;
                if !this.valid(cx) { this.status = "Owner changed; import discarded.".into(); }
                else { this.status = match result {
                    Ok(Some(schema)) => { this.schema = schema; this.choices_dirty = true; "Imported. Select a unary or server-streaming method. Existing response text is preserved; validate before applying.".into() },
                    Ok(None) => "Import canceled; draft unchanged.".into(),
                    Err(e) => e,
                }; }
                cx.notify();
            });
        }).detach();
    }
    fn validate_response(&mut self, apply: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending || !self.valid(cx) {
            return;
        }
        let method = self.method.read(cx).selected_value().cloned().unwrap_or_default();
        let terminal = self.terminal.read(cx).selected_value().and_then(|value| grpc_authoring::STATUS_CHOICES.iter().position(|label| label == value));
        let Some(terminal) = terminal else { self.status = "Select a terminal status".into(); cx.notify(); return; };
        let result = grpc_authoring::prepare(&self.schema, grpc_authoring::ResponseInput {
            method: &method,
            response: self.response.read(cx).value().as_ref(),
            interval_ms: self.interval.read(cx).value().as_ref(),
            terminal_status: terminal as u32,
            metadata: self.metadata.read(cx).value().as_ref(),
        });
        let config = match result {
            Ok(v) => v,
            Err(e) => {
                self.status = e;
                cx.notify();
                return;
            }
        };
        let controller = self.controller.clone();
        let candidate = config.clone();
        let job = tokio::spawn(async move { controller.validate_grpc_custom(candidate).await });
        self.pending = true;
        self.status = "Validating response against the output descriptor...".into();
        cx.notify();
        let handle = window.window_handle();
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = cx.update_window(handle, |_, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.pending = false;
                    if !this.valid(cx) {
                        this.status = "Owner changed; apply discarded.".into();
                        cx.notify();
                        return;
                    }
                    match result {
                        Ok(Ok(())) => {
                            if apply { this.store(Some(config), window, cx); }
                            else { this.status = "All response messages match the loaded output type. Nothing applied or started.".into(); cx.notify(); }
                        }
                        Ok(Err(e)) => {
                            this.status = e.user_message();
                            cx.notify();
                        }
                        Err(_) => {
                            this.status = "Validation interrupted; nothing applied.".into();
                            cx.notify();
                        }
                    }
                });
            });
        })
        .detach();
    }
    fn store(
        &mut self,
        config: Option<GrpcCustomConfig>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.valid(cx) {
            return;
        }
        let text = serde_json::to_string(&config).expect("serializable custom config");
        self.target
            .update(cx, |input, cx| input.set_value(text, window, cx));
        let _ = self.owner.update(cx, |owner, cx| {
            owner.schedule_gui_session_save(cx);
            cx.notify();
        });
        window.close_dialog(cx);
    }
}
impl Render for CustomEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if std::mem::take(&mut self.choices_dirty) {
            let methods: Vec<String> = self
                .schema
                .methods
                .iter()
                .filter(|m| !m.client_streaming)
                .map(|m| m.path.clone())
                .collect();
            self.method.update(cx, |input, cx| {
                input.set_items(SearchableVec::new(methods), window, cx);
                input.set_selected_index(None, window, cx);
            });
        }
        let disabled = self.pending || !self.valid(cx);
        let streaming = self.schema.methods.iter().any(|m| m.server_streaming && Some(&m.path) == self.method.read(cx).selected_value());
        v_flex().w_full().min_w_0().flex_shrink_0().gap_2()
            .child("Configure one unary or finite server-streaming method. Apply never starts a listener. Profile delay, pre-response status, authentication and TLS still apply.")
            .child(div().text_sm().text_color(cx.theme().muted_foreground)
                .child("Streams: 1-32 typed messages, <=256 KiB, <=300 s; final status follows the last message. Custom client/bidirectional streams are unsupported."))
            .child(h_flex().gap_2().flex_wrap()
                .child(Button::new("custom-import").label(tr("Import .proto")).disabled(disabled).on_click(cx.listener(|this, _, _, cx| this.import(cx))))
                .child(Button::new("custom-import-descriptor").label(tr("Import descriptor set")).disabled(disabled).on_click(cx.listener(|this, _, _, cx| this.import_descriptor(cx))))
                .child(Button::new("custom-output-guide").label(tr("Output fields")).disabled(disabled || self.method.read(cx).selected_value().is_none()).on_click(cx.listener(|this, _, window, cx| this.output_guide(window, cx))))
                .child(Button::new("custom-builtin").label(if self.confirm_builtin { "Confirm built-in reset" } else { "Use built-in fixture" }).disabled(disabled).on_click(cx.listener(|this, _, window, cx| { if this.confirm_builtin { this.store(None, window, cx); } else { this.confirm_builtin=true; this.status="Click again to discard this custom configuration and use the built-in fixture. Nothing starts automatically.".into(); cx.notify(); } }))))
            .child(Select::new(&self.method).placeholder(tr("Search service / method")).w_full().disabled(disabled))
            .child(Label::new(format!("{} supported / {} total methods. Selected mode: {}. Existing response text is never automatically converted.", self.schema.methods.iter().filter(|method| !method.client_streaming).count(), self.schema.methods.len(), if streaming { "Server stream" } else { "Unary / unselected" })).text_sm().whitespace_normal())
            .when(streaming, |view| view.child(h_flex().gap_2()
                .child(v_flex().flex_1().child(tr("Stream interval (10-10000 ms)")).child(Input::new(&self.interval).disabled(disabled)))
                .child(v_flex().flex_1().child(tr("Terminal status (0-16)")).child(Select::new(&self.terminal).disabled(disabled)))))
            .child(if streaming { "Response JSON array (output messages, in order)" } else { "Response JSON (output type)" })
            .child(div().h(px(160.)).flex_shrink_0().overflow_hidden().child(Editor::new(&self.response).h_full().disabled(disabled)))
            .child("Response metadata: [[\"x-example\", \"value\"]] (ASCII x-* only). Sent as initial headers on success and as error trailers on non-OK status; successful custom trailers are not configurable.")
            .child(div().h(px(96.)).flex_shrink_0().overflow_hidden().child(Editor::new(&self.metadata).h_full().disabled(disabled)))
    }
}
impl RustmanAppView {
    pub(super) fn open_grpc_service_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let target = self.local_services.config_inputs[&SimulatorKind::Grpc]["custom"].clone();
        let original = target.read(cx).value().to_string();
        let config: Option<GrpcCustomConfig> = match serde_json::from_str(&original) {
            Ok(v) => v,
            Err(_) => {
                self.set_local_error_message("Invalid saved custom configuration", cx);
                return;
            }
        };
        let schema_service = self.grpc.read(cx).schema_service();
        let schema = match config
            .as_ref()
            .map(|c| schema_service.inspect(&c.descriptors))
            .transpose()
        {
            Ok(v) => v.unwrap_or_default(),
            Err(e) => {
                self.set_local_error_message(e.user_message(), cx);
                return;
            }
        };
        let owner = cx.entity();
        let view = cx.new(|cx| {
            cx.observe(&owner, |_, _, cx| cx.notify()).detach();
            cx.subscribe(&target, |this: &mut CustomEditor, _, event, cx| {
                if matches!(event, InputEvent::Change) {
                    this.changed = true;
                    cx.notify();
                }
            })
            .detach();
            let methods: Vec<String> = schema
                .methods
                .iter()
                .filter(|m| !m.client_streaming)
                .map(|m| m.path.clone())
                .collect();
            let selected = config
                .as_ref()
                .and_then(|c| methods.iter().position(|m| m == &c.method))
                .map(IndexPath::new);
            CustomEditor {
                owner: owner.downgrade(),
                target,
                workspace: self.workspaces.identity(),
                original,
                changed: false,
                schema_service,
                controller: self.local_services.controller.clone(),
                schema,
                method: cx.new(|cx| {
                    SelectState::new(SearchableVec::new(methods), selected, window, cx)
                        .searchable(true)
                }),
                response: cx.new(|cx| {
                    EditorState::new(window, cx)
                        .default_value(config.as_ref().map_or_else(|| "{}".into(), |c| match &c.response {
                            GrpcCustomResponse::Unary { json } => json.clone(),
                            GrpcCustomResponse::ServerStream { messages, .. } => format!("[\n{}\n]", messages.join(",\n")),
                        }))
                }),
                interval: cx.new(|cx| InputState::new(window, cx).default_value(config.as_ref().map_or(100, |c| match c.response { GrpcCustomResponse::ServerStream { interval_ms, .. } => interval_ms, _ => 100 }).to_string())),
                terminal: cx.new(|cx| SelectState::new(SearchableVec::new(grpc_authoring::STATUS_CHOICES.to_vec()), Some(IndexPath::new(config.as_ref().map_or(0, |c| match c.response { GrpcCustomResponse::ServerStream { terminal_status, .. } => terminal_status as usize, _ => 0 }))), window, cx)),
                confirm_builtin: false,
                metadata: cx.new(|cx| {
                    EditorState::new(window, cx).default_value(config.as_ref().map_or_else(
                        || "[]".into(),
                        |c| serde_json::to_string_pretty(&c.metadata).unwrap(),
                    ))
                }),
                pending: false,
                choices_dirty: false,
                status: "Import a schema or edit the saved response. No listener is started."
                    .into(),
            }
        });
        view.update(cx, |this, cx| {
            cx.subscribe(&this.method, |this, _, _: &gpui_kit::component::select::SelectEvent<SearchableVec<String>>, cx| {
                this.confirm_builtin = false;
                this.status = "Method changed; response input retained. Validate before applying.".into();
                cx.notify();
            }).detach();
            cx.subscribe(&this.terminal, |this, _, _: &gpui_kit::component::select::SelectEvent<SearchableVec<&'static str>>, cx| {
                this.confirm_builtin = false;
                this.status = "Terminal status changed; validate before applying.".into();
                cx.notify();
            }).detach();
            for editor in [&this.response, &this.metadata] {
                cx.subscribe(editor, |this, _, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::Change) {
                        this.confirm_builtin = false;
                        this.status = "Unvalidated changes; nothing applied or started.".into();
                        cx.notify();
                    }
                }).detach();
            }
            cx.subscribe(&this.interval, |this, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.confirm_builtin = false;
                    this.status = "Interval changed; validate before applying.".into(); cx.notify();
                }
            }).detach();
        });
        self.open_deferred_dialog(cx, move |dialog, window, cx| {
            let layout = ui_layout::DialogLayout::new(window.viewport_size(), px(860.));
            let editor = view.read(cx);
            let disabled = editor.pending || !editor.valid(cx);
            let status = if editor.valid(cx) { editor.status.clone() }
                else { "Configuration/workspace changed. Close and reopen this editor.".into() };
            let apply = view.clone();
            let validate = view.clone();
            let footer = DialogFooter::new().items_center()
                .child(div().id("custom-status").flex_1().min_w_0().text_sm().max_h(px(64.)).overflow_hidden()
                    .tooltip({ let status = status.clone(); move |window, cx| gpui_kit::component::tooltip::Tooltip::new(status.clone()).build(window, cx) })
                    .child(status))
                .child(Button::new("custom-cancel").label(tr("Cancel")).flex_shrink_0()
                    .on_click(|_, window, cx| window.close_dialog(cx)))
                .child(Button::new("custom-validate").label(tr("Validate only")).flex_shrink_0()
                    .disabled(disabled).on_click(move |_, window, cx| validate.update(cx, |editor, cx| editor.validate_response(false, window, cx))))
                .child(Button::new("custom-apply").label(tr("Validate and apply")).primary().flex_shrink_0()
                    .disabled(disabled).loading(editor.pending)
                    .on_click(move |_, window, cx| apply.update(cx, |editor, cx| editor.validate_response(true, window, cx))));
            layout
                .frame(dialog)
                .title(tr("Custom gRPC service"))
                .child(layout.scrolling_form(px(460.)).child(view.clone()))
                .footer(footer)
        });
    }
}
