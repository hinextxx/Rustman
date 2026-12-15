//! Native gRPC workspace. Business policy and transport are injected ports.
use gpui_kit::component::input::EditorState;
mod actions;
mod authoring;
mod render;
use super::*;
use gpui_kit::component::{
    input::{Input, InputEvent},
    select::{Select, SelectEvent, SelectGroup},
    text::TextView,
    Disableable,
};
use rustman_application::{
    domain::request::{GrpcDefinition, ProtocolDefinition},
    grpc::{GrpcControl, GrpcService},
    protocol::grpc::*,
};

pub(super) enum WorkspaceEvent {
    Copied(&'static str),
    Examples,
    Security(Option<String>),
    IdentityChanged,
    EndpointVariables,
}
pub(super) struct GrpcWorkspace {
    service: GrpcService,
    tx: GuiIntentSender,
    id: Option<String>,
    preferred_id: Option<String>,
    name: Entity<InputState>,
    endpoint: Entity<InputState>,
    message: Entity<EditorState>,
    metadata: Entity<EditorState>,
    timeout: Entity<InputState>,
    method: Entity<SelectState<SearchableVec<SelectGroup<String>>>>,
    schema: GrpcSchema,
    schema_lifecycle: super::schema_lifecycle::SchemaLifecycle,
    details_key: String,
    details: SharedString,
    details_revision: u64,
    definition: GrpcDefinition,
    context: crate::gui::environment::TemplateContext,
    pending: Option<(String, GrpcDefinition)>,
    schema_pending: bool,
    hydrating: bool,
    tab: usize,
    response_tab: usize,
    control: Option<GrpcControl>,
    job: Option<Task<()>>,
    edit_job: Option<Task<()>>,
    busy: bool,
    generation: u64,
    status: String,
    headers: Vec<(String, String)>,
    trailers: Vec<(String, String)>,
    messages: VecDeque<String>,
    message_bytes: usize,
    total_messages: usize,
    preview: SharedString,
    message_index: usize,
    preview_revision: u64,
    awaiting_created: Option<GrpcDefinition>,
    call_context: Option<crate::gui::environment::TemplateContext>,
    requests: Vec<(String, String)>,
}
impl EventEmitter<WorkspaceEvent> for GrpcWorkspace {}
impl GrpcWorkspace {
    pub(super) fn schema_service(&self) -> GrpcService { self.service.clone() }
    pub(super) fn example_payload(&self, cx: &App) -> Result<rustman_application::payload_examples::OperationPayload, String> {
        if self.busy || self.pending.is_some() || self.awaiting_created.is_some() {
            return Err("Finish the active gRPC operation before loading examples".into());
        }
        let draft = self.capture(cx)?;
        Ok(rustman_application::payload_examples::OperationPayload::Grpc { method: draft.method, message: draft.message })
    }
    pub(super) fn load_example_message(&mut self, method: &str, message: &str, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        let rustman_application::payload_examples::OperationPayload::Grpc { method: current, .. } = self.example_payload(cx)? else { unreachable!() };
        if current != method { return Err("Select the example's original gRPC method before loading it".into()); }
        self.message.update(cx, |state, cx| state.set_value(message.to_owned(), window, cx));
        self.schedule_edit(cx);
        Ok(())
    }
    pub(super) fn endpoint_input(&self) -> Entity<InputState> { self.endpoint.clone() }
    pub(super) fn endpoint_editable(&self) -> bool { !self.busy && self.awaiting_created.is_none() }
    pub(super) fn shutdown_service(&self) -> GrpcService { self.service.clone() }
    pub(super) fn new(
        service: GrpcService,
        tx: GuiIntentSender,
        preferred_id: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let name = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value("Untitled gRPC Request")
                .localized_placeholder("Request name", window, cx)
        });
        let endpoint =
            cx.new(|cx| InputState::new(window, cx).placeholder("http://localhost:50051"));
        let message = cx.new(|cx| {
            EditorState::new(window, cx).language("json")
                .localized_placeholder("JSON request message", window, cx)
        });
        let metadata = cx.new(|cx| {
            EditorState::new(window, cx).language("json")
                .default_value("[]")
                .localized_placeholder("Metadata rows: key, value, enabled", window, cx)
        });
        let timeout = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value("30000")
                .localized_placeholder("Deadline (ms)", window, cx)
        });
        let method = cx.new(|cx| SelectState::new(SearchableVec::new(vec![]), None, window, cx).searchable(true));
        for input in [&name, &endpoint, &timeout] {
            cx.subscribe(input, |this, _, event, cx| {
                if matches!(event, InputEvent::Change) && !this.hydrating {
                    this.schedule_edit(cx);
                }
            })
            .detach();
        }
        for editor in [&message, &metadata] {
            cx.subscribe(editor, |this, _, event, cx| {
                if matches!(event, InputEvent::Change) && !this.hydrating {
                    this.schedule_edit(cx);
                }
            })
            .detach();
        }
        cx.subscribe(&endpoint, |this, _, event, cx| {
            if matches!(event, InputEvent::Change) && !this.hydrating {
                this.invalidate_schema();
                cx.notify();
            }
        }).detach();
        cx.subscribe(&metadata, |this, _, event, cx| {
                if matches!(event, InputEvent::Change) && !this.hydrating {
                    this.invalidate_schema();
                    cx.notify();
                }
        }).detach();
        cx.subscribe(&method, |this, _, event, cx| {
            if matches!(event, SelectEvent::Confirm(_)) && !this.hydrating {
                this.schedule_edit(cx);
            }
        })
        .detach();
        Self {
            service,
            tx,
            id: None,
            preferred_id,
            name,
            endpoint,
            message,
            metadata,
            timeout,
            method,
            schema: Default::default(),
            schema_lifecycle: Default::default(),
            details_key: String::new(),
            details: SharedString::default(),
            details_revision: 0,
            definition: Default::default(),
            context: crate::gui::environment::capture_environment([]),
            pending: None,
            schema_pending: false,
            hydrating: false,
            tab: 0,
            response_tab: 0,
            control: None,
            job: None,
            edit_job: None,
            busy: false,
            generation: 0,
            status: "Discover a service or import .proto files".into(),
            headers: vec![],
            trailers: vec![],
            messages: VecDeque::new(),
            message_bytes: 0,
            total_messages: 0,
            preview: SharedString::default(),
            message_index: 0,
            preview_revision: 0,
            awaiting_created: None,
            call_context: None,
            requests: vec![],
        }
    }
    pub(super) fn sync(
        &mut self,
        snapshot: &GuiSnapshot,
        context: crate::gui::environment::TemplateContext,
        cx: &mut Context<Self>,
    ) -> bool {
        self.context = context;
        if snapshot.status.last_error.is_some() { self.awaiting_created = None; }
        self.requests = snapshot
            .sidebar
            .requests
            .iter()
            .filter(|r| matches!(r.definition.protocol, ProtocolDefinition::Grpc(_)))
            .map(|r| (r.id.clone(), r.name.clone()))
            .collect();
        let selected = snapshot
            .sidebar
            .selected_request_id
            .as_ref()
            .and_then(|id| snapshot.sidebar.requests.iter().find(|r| &r.id == id));
        let selected_grpc =
            selected.filter(|r| matches!(r.definition.protocol, ProtocolDefinition::Grpc(_)));
        let request = selected_grpc.or_else(|| {
            self.request_id()
                .and_then(|id| snapshot.sidebar.requests.iter().find(|r| &r.id == id))
        });
        if let Some(request) = request {
            if let ProtocolDefinition::Grpc(draft) = &request.definition.protocol {
                if self.id.as_ref() != Some(&request.id) {
                    if self.id.is_none() && self.awaiting_created.take().as_ref() == Some(draft) {
                        self.id = Some(request.id.clone());
                        self.definition = draft.clone();
                        cx.emit(WorkspaceEvent::IdentityChanged);
                        cx.notify();
                        return false;
                    }
                    self.cancel(cx);
                    self.id = Some(request.id.clone());
                    self.preferred_id = None;
                    cx.emit(WorkspaceEvent::IdentityChanged);
                    self.pending = Some((request.name.clone(), draft.clone()));
                    self.definition = draft.clone();
                    self.schema_lifecycle = Default::default();
                    self.status = "Ready".into();
                    self.schema = if draft.descriptors.is_empty() {
                        Default::default()
                    } else {
                        match self.service.inspect(&draft.descriptors) {
                            Ok(schema) => { self.schema_lifecycle = super::schema_lifecycle::SchemaLifecycle::local(); schema }
                            Err(error) => { self.schema_lifecycle.failed(); self.status = error.user_message(); Default::default() }
                        }
                    };
                    self.schema_pending = true;
                    self.clear_response();
                    cx.notify();
                    return selected_grpc.is_some();
                }
                if self.definition.security != draft.security { self.invalidate_schema(); }
                self.definition.security = draft.security.clone();
            }
        }
        if self
            .id
            .as_ref()
            .is_some_and(|id| !self.requests.iter().any(|(key, _)| key == id))
        {
            self.cancel(cx);
            self.id = None;
            self.pending = Some(("Untitled gRPC Request".into(), Default::default()));
            self.schema = Default::default();
            self.schema_lifecycle = Default::default();
            self.schema_pending = true;
            self.clear_response();
        }
        cx.notify();
        false
    }
    pub(super) fn request_id(&self) -> Option<&String> {
        self.id.as_ref().or(self.preferred_id.as_ref())
    }
    fn hydrate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.hydrating = true;
        if let Some((name, draft)) = self.pending.take() {
            for (input, value) in [
                (&self.name, name),
                (&self.endpoint, draft.endpoint),
                (&self.timeout, draft.timeout_ms.to_string()),
            ] {
                input.update(cx, |state, cx| {
                    if state.value() != value {
                        state.set_value(value, window, cx);
                    }
                });
            }
            for (editor, value) in [
                (&self.message, draft.message),
                (&self.metadata, serde_json::to_string_pretty(&draft.metadata).unwrap_or_default()),
            ] {
                editor.update(cx, |state, cx| {
                    if state.value() != value {
                        state.set_value(value, window, cx);
                    }
                });
            }
        }
        if self.schema_pending {
            let methods = self
                .schema
                .methods
                .iter()
                .map(|m| m.path.clone())
                .collect::<Vec<_>>();
            let selected = self.definition.method.clone();
            let groups = method_groups(methods);
            self.method.update(cx, |state, cx| {
                state.set_items(SearchableVec::new(groups), window, cx);
                state.set_selected_value(&selected, window, cx);
            });
            self.details_key.clear();
            self.details_revision = self.details_revision.wrapping_add(1);
            self.details = "Choose a method to inspect request and response fields.".into();
            self.schema_pending = false;
        }
        self.hydrating = false;
        let method = self.method.read(cx).selected_value().cloned().unwrap_or_default();
        if self.details_key != method {
            self.details_key = method.clone();
            self.details_revision = self.details_revision.wrapping_add(1);
            self.details = self.service.describe(&self.schema, &method)
                .map(schema_markdown).unwrap_or_else(|e| e.user_message()).into();
        }
    }
    fn replace_schema(&mut self, schema: GrpcSchema, cx: &App) -> bool {
        let previous = self.method.read(cx).selected_value().map(String::as_str);
        self.definition.method = method_after_schema_reload(previous, &schema);
        let removed = previous.is_some_and(|s| !s.is_empty()) && self.definition.method.is_empty();
        self.schema = schema;
        self.schema_pending = true;
        removed
    }
    pub(super) fn invalidate_schema(&mut self) { self.schema_lifecycle.invalidate(); }
    pub(in crate::gui::views::app_view) fn capture(&self, cx: &App) -> Result<GrpcDefinition, String> {
        let timeout_ms = self
            .timeout
            .read(cx)
            .value()
            .parse::<u64>()
            .map_err(|_| "Deadline must be a whole number of milliseconds".to_string())?;
        if !(100..=300_000).contains(&timeout_ms) {
            return Err("Deadline must be 100 to 300000 ms".into());
        }
        let metadata = rustman_application::input_rows::parse_input_rows(
            self.metadata.read(cx).value().as_ref(),
        )?;
        Ok(GrpcDefinition {
            endpoint: self.endpoint.read(cx).value().to_string(),
            message: self.message.read(cx).value().to_string(),
            method: if self.schema_pending {
                self.definition.method.clone()
            } else {
                self.method
                    .read(cx)
                    .selected_value()
                    .cloned()
                    .unwrap_or_default()
            },
            metadata,
            timeout_ms,
            descriptors: self.schema.descriptors.clone(),
            security: self.definition.security.clone(),
        })
    }
    fn update_intent(&self, cx: &App) -> Result<GuiIntent, String> {
        let draft = Box::new(self.capture(cx)?);
        let name = self.name.read(cx).value().to_string();
        if name.trim().is_empty() {
            return Err("Request name cannot be empty".into());
        }
        Ok(match &self.id {
            Some(id) => GuiIntent::SetGrpcRequest {
                request_id: id.clone(),
                name,
                draft,
            },
            None => GuiIntent::CreateGrpcRequest { name, draft },
        })
    }
    fn schedule_edit(&mut self, cx: &mut Context<Self>) {
        if self.id.is_none() {
            return;
        }
        self.edit_job = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(200))
                .await;
            let _ = this.update(cx, |this, cx| {
                if let Ok(intent) = this.update_intent(cx) {
                    if let Err(error) = this.tx.send(intent) {
                        this.status = error.message().into();
                        cx.notify();
                    }
                }
            });
        }));
    }
    pub(super) fn flush(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        if self.pending.is_some() { return Ok(()); }
        self.edit_job.take();
        if self.id.is_none()
            && self.endpoint.read(cx).value().is_empty()
            && self.message.read(cx).value().is_empty()
            && self.schema.descriptors.is_empty()
        {
            return Ok(());
        }
        let intent = self.update_intent(cx)?;
        let draft = self.id.is_none().then(|| self.capture(cx)).transpose()?;
        self.tx.send(intent).map_err(|e| e.message().to_string())?;
        self.awaiting_created = draft;
        Ok(())
    }
    pub(super) fn save(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.awaiting_created.is_some() { return; }
        self.edit_job.take();
        let result = self.capture(cx).and_then(|draft| {
            let name = self.name.read(cx).value().to_string();
            if name.trim().is_empty() {
                return Err("Request name cannot be empty".into());
            }
            self.tx.send(GuiIntent::SaveGrpcRequest {
                request_id: self.id.clone(),
                name,
                draft: Box::new(draft),
            }).map_err(|e| e.message().into())
        });
        if result.is_ok() && self.id.is_none() { self.awaiting_created = self.capture(cx).ok(); }
        self.status = match result {
            Ok(()) => "Save requested".into(),
            Err(error) => error,
        };
        cx.notify();
    }
    pub(super) fn new_request(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            self.status = "Cancel the current call first".into();
            cx.notify();
            return;
        }
        let mut intents = Vec::new();
        if self.id.is_some() || !self.endpoint.read(cx).value().is_empty() || !self.message.read(cx).value().is_empty() {
            match self.update_intent(cx) {
                Ok(intent) => intents.push(intent),
                Err(e) => {
                    self.status = e;
                    cx.notify();
                    return;
                }
            }
        }
        intents.push(GuiIntent::CreateGrpcRequest {
            name: "Untitled gRPC Request".into(),
            draft: Box::default(),
        });
        if let Err(e) = self.tx.send_batch(intents) {
            self.status = e.message().into();
        }
        cx.notify();
    }
    pub(super) fn focus_endpoint(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.endpoint.focus_handle(cx).focus(window, cx);
    }
    fn clear_response(&mut self) {
        self.message_index = 0;
        self.messages.clear();
        self.message_bytes = 0;
        self.total_messages = 0;
        self.preview = SharedString::default();
        self.headers.clear();
        self.trailers.clear();
    }
    fn push_message(&mut self, message: String) {
        self.total_messages += 1;
        self.message_bytes += message.len();
        self.messages.push_back(message);
        while self.messages.len() > 100 || self.message_bytes > 2 * 1024 * 1024 {
            if let Some(old) = self.messages.pop_front() {
                self.message_bytes -= old.len();
            }
        }
        self.message_index = self.messages.len().saturating_sub(1);
        self.refresh_preview();
    }
    fn refresh_preview(&mut self) {
        self.preview_revision = self.preview_revision.wrapping_add(1);
        let display = self
            .messages
            .get(self.message_index)
            .map(String::as_str)
            .unwrap_or_default();
        let end = display.floor_char_boundary(display.len().min(32 * 1024));
        self.preview = super::markdown_code_block("json", &display[..end]).into();
    }
    pub(super) fn cancel(&mut self, cx: &mut Context<Self>) {
        self.generation += 1;
        if let Some(mut c) = self.control.take() {
            c.cancel();
        }
        self.job.take();
        self.schema_lifecycle.cancel();
        self.busy = false;
        self.status = "Canceled".into();
        cx.notify();
    }
}

fn method_after_schema_reload(current: Option<&str>, schema: &GrpcSchema) -> String {
    if let Some(path) = current.filter(|s| !s.is_empty()) {
        return schema.methods.iter().find(|m| m.path == path).map(|m| m.path.clone()).unwrap_or_default();
    }
    schema.methods.iter().find(|m| !m.client_streaming && !m.server_streaming)
        .or_else(|| schema.methods.first()).map(|m|m.path.clone()).unwrap_or_default()
}

fn method_groups(methods: Vec<String>) -> Vec<SelectGroup<String>> {
    let mut groups = std::collections::BTreeMap::<String, Vec<String>>::new();
    for method in methods {
        let service = method.trim_start_matches('/').split('/').next().unwrap_or("Service").to_string();
        groups.entry(service).or_default().push(method);
    }
    groups.into_iter().map(|(title, items)| SelectGroup::new(title).items(items)).collect()
}
fn schema_markdown(details: GrpcMethodDetails) -> String {
    let mut text = String::new();
    for (response, name) in [(false, details.input_type), (true, details.output_type)] {
        text.push_str(&format!("### {}: `{name}`\n\n| JSON field | Type | Cardinality |\n| --- | --- | --- |\n", if response {"Response"} else {"Request"}));
        for field in details.fields.iter().filter(|field| field.response == response) {
            text.push_str(&format!("| `{}` | {} | {} |\n", field.path, field.field_type, field.cardinality));
        }
        text.push('\n');
    }
    text.push_str("Templates omit oneof choices and recursive expansion; choose fields explicitly.\n");
    if details.truncated { text.push_str("\nInspection limited to 128 fields per direction (256 total) / 8 levels; recursive references are not expanded.\n"); }
    text
}
