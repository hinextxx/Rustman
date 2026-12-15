//! Ordered scenario authoring uses native Kit controls and saved request references.
use super::*;
mod industrial_form;
mod bindings;
mod framing;
mod messages;
mod exchange;
mod actions;
mod presentation;
use actions::{actions, source_actions, action_label, action_value};
use gpui_kit::component::input::{Editor, EditorState, InputEvent};
use gpui_kit::component::select::SelectEvent;
use rustman_application::{
    domain::{
        scenario::{
            ScenarioProfile, ScenarioSource, ScenarioStep, StepAction,
        },
        RequestId, StepId,
    },
    runner::{scenario::profiles::ScenarioProfiles, RunProtocol},
};

#[derive(Clone)]
struct RequestChoice {
    id: RequestId,
    name: String,
}
impl SelectItem for RequestChoice {
    type Value = RequestId;
    fn title(&self) -> SharedString {
        self.name.clone().into()
    }
    fn value(&self) -> &RequestId {
        &self.id
    }
}
struct StepFields {
    name: Entity<InputState>,
    last_action: &'static str,
    action_choices: Vec<&'static str>,
    industrial: Option<Entity<industrial_form::IndustrialForm>>,
    opcua: bool,
    plc: bool,
    request: Entity<SelectState<Vec<RequestChoice>>>,
    action: Entity<SelectState<Vec<&'static str>>>,
    bindings: Entity<bindings::BindingsEditor>,
    framing: Entity<framing::FramingEditor>,
    messages: Entity<messages::MessageEditor>,
    reply_topic: Entity<InputState>,
    command_pointer: Entity<InputState>,
    reply_pointer: Entity<InputState>,
    scope: Entity<InputState>,
    lifetime: Entity<InputState>,
    event_pointer: Entity<InputState>,
    expected_variable: Entity<InputState>,
    rules: Entity<rule_editor::RuleEditor>,
    _subscriptions: Vec<Subscription>,
}
pub(super) struct ScenarioEditor {
    catalog: RunCatalog,
    profiles: ScenarioProfiles,
    draft: ScenarioProfile,
    initial_draft: ScenarioProfile,
    name: Entity<InputState>,
    choice: Entity<SelectState<Vec<ProfileChoice>>>,
    iterations: Entity<InputState>,
    timeout: Entity<InputState>,
    environment: Entity<SelectState<Vec<EnvironmentChoice>>>,
    selected: Option<usize>,
    fields: Option<StepFields>,
    error: Option<String>,
    submitted: Option<ScenarioProfile>,
    delete_confirm: bool,
    _subscriptions: Vec<Subscription>,
}
enum EditorEvent {
    Intent(Box<GuiIntent>),
    Run(RunProfileId, bool),
    LastReport,
    Import,
    Export(RunProfileId),
}
impl EventEmitter<EditorEvent> for ScenarioEditor {}


impl ScenarioEditor {
    fn review(&mut self, cx: &mut Context<Self>) {
        match self.current(cx).and_then(|profile| { profile.validate()?; Ok(profile) }) {
            Ok(profile) => cx.emit(EditorEvent::Intent(Box::new(GuiIntent::ReviewScenario { profile }))),
            Err(error) => self.error = Some(error),
        }
        cx.notify();
    }
    fn reset_action_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(fields) = self.fields.as_mut() else { return; };
        let Some(label) = fields.action.read(cx).selected_value().copied() else { return; };
        if label == fields.last_action { return; }
        let old = fields.last_action;
        fields.last_action = label;
        let (value, count) = match label {
            "Modbus write / readback" => (Some("[0]"), None),
            "CoAP exchange" => (Some("2.05"), None),
            "TCP exchange" | "Serial exchange" => (None, None),
            "gRPC input stream" => (None, Some("1")),
            "GraphQL subscription" | "gRPC server stream" => (None, Some("3")),
            "OPC UA notifications" => (None, Some("1")),
            "Socket.IO ACK" => (None, Some("30000")),
            "SSE Listen" | "Await event" | "Close listener" if !matches!(old,"SSE Listen"|"Await event"|"Close listener") => (Some("events"), Some("60000")),
            _ => (None, None),
        };
        if let Some(value) = value { fields.scope.update(cx, |s,cx|s.set_value(value,window,cx)); }
        if let Some(value) = count { fields.lifetime.update(cx, |s,cx|s.set_value(value,window,cx)); }
    }
    fn new(
        catalog: RunCatalog,
        profiles: ScenarioProfiles,
        options: RunOptions,
        environments: Vec<EnvironmentChoice>,
        environment: Option<EnvironmentId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let draft = ScenarioProfile {
            version: 1,
            id: RunProfileId::new(),
            name: "New scenario".into(),
            collection: catalog.collection,
            environment,
            options,
            steps: vec![],
        };
        let name = cx.new(|cx| InputState::new(window, cx).default_value(draft.name.clone()));
        let iterations = cx.new(|cx| {
            InputState::new(window, cx).default_value(draft.options.iterations.to_string())
        });
        let timeout = cx.new(|cx| {
            InputState::new(window, cx).default_value(draft.options.timeout_ms.to_string())
        });
        let environment_index = environments
            .iter()
            .position(|e| e.id == environment)
            .unwrap_or(0);
        let environment = cx.new(|cx| {
            SelectState::new(
                environments,
                Some(IndexPath::new(environment_index)),
                window,
                cx,
            )
        });
        let choice = cx.new(|cx| {
            SelectState::new(
                vec![ProfileChoice {
                    id: None,
                    name: "New scenario".into(),
                }],
                Some(IndexPath::new(0)),
                window,
                cx,
            )
        });
        let mut subscriptions = Vec::new();
        for input in [&name, &iterations, &timeout] {
            subscriptions.push(cx.subscribe(input, |this, _, _: &InputEvent, cx| {
                this.error = None;
                cx.notify();
            }));
        }
        subscriptions.push(cx.subscribe(
            &environment,
            |_, _, _: &SelectEvent<Vec<EnvironmentChoice>>, cx| cx.notify(),
        ));
        let mut editor = Self {
            catalog,
            profiles: ScenarioProfiles::default(),
            initial_draft: draft.clone(),
            draft,
            name,
            choice,
            iterations,
            timeout,
            environment,
            selected: None,
            fields: None,
            error: None,
            submitted: None,
            delete_confirm: false,
            _subscriptions: subscriptions,
        };
        editor.accept_profiles(profiles, None, window, cx);
        editor
    }
    fn accept_profiles(
        &mut self,
        profiles: ScenarioProfiles,
        selected: Option<RunProfileId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let preserve_newer_edits = selected == Some(self.draft.id)
            && self.submitted.as_ref().is_some_and(|submitted| self.current(cx).as_ref() != Ok(submitted));
        self.submitted = None;
        let mut choices = vec![ProfileChoice {
            id: None,
            name: "New scenario".into(),
        }];
        choices.extend(
            profiles
                .profiles
                .iter()
                .filter(|p| p.collection == self.catalog.collection)
                .map(|p| ProfileChoice {
                    id: Some(p.id),
                    name: p.name.clone(),
                }),
        );
        self.choice.update(cx, |choice, cx| {
            choice.set_items(choices, window, cx);
            choice.set_selected_value(&selected, window, cx);
        });
        let deleted = self.profiles.profiles.iter().any(|p| p.id == self.draft.id)
            && !profiles.profiles.iter().any(|p| p.id == self.draft.id);
        self.profiles = profiles;
        if preserve_newer_edits {
            cx.notify();
            return;
        }
        if deleted {
            self.reset_new_draft();
            self.restore_fields(window, cx);
        }
        if let Some(saved) = selected
            .and_then(|id| self.profiles.profiles.iter().find(|p| p.id == id))
            .cloned()
        {
            self.draft = saved;
            self.restore_fields(window, cx);
        }
        self.delete_confirm = false;
        cx.notify();
    }
    fn restore_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.name
            .update(cx, |s, cx| s.set_value(self.draft.name.clone(), window, cx));
        self.iterations.update(cx, |s, cx| {
            s.set_value(self.draft.options.iterations.to_string(), window, cx)
        });
        self.timeout.update(cx, |s, cx| {
            s.set_value(self.draft.options.timeout_ms.to_string(), window, cx)
        });
        self.environment.update(cx, |s, cx| {
            s.set_selected_value(&self.draft.environment, window, cx)
        });
        self.fields = None;
        self.selected = None;
        self.error = None;
        if !self.draft.steps.is_empty() {
            self.select(0, window, cx);
        }
    }
    fn current(&self, cx: &App) -> Result<ScenarioProfile, String> {
        let mut draft = self.draft.clone();
        draft.name = self.name.read(cx).value().trim().to_string();
        draft.environment = self
            .environment
            .read(cx)
            .selected_value()
            .copied()
            .flatten();
        draft.options = parse_options(
            &self.iterations.read(cx).value(),
            &draft.options.delay_ms.to_string(),
            &self.timeout.read(cx).value(),
            draft.options.stop_on_failure,
        )?;
        if let (Some(index), Some(fields)) = (self.selected, &self.fields) {
            let step = &mut draft.steps[index];
            step.name = fields.name.read(cx).value().trim().to_string();
            step.source = if let Some(editor) = &fields.industrial {
                editor.read(cx).current(cx)?
            } else {
                ScenarioSource::SavedRequest(
                    fields
                        .request
                        .read(cx)
                        .selected_value()
                        .copied()
                        .ok_or("Choose a saved request")?,
                )
            };
            step.action = action_value(
                fields
                    .action
                    .read(cx)
                    .selected_value()
                    .copied()
                    .ok_or("Choose a step action")?,
            )?;
            if let StepAction::MqttCommand(reply) = &mut step.action {
                reply.topic = fields.reply_topic.read(cx).value().trim().into();
                reply.command_pointer = fields.command_pointer.read(cx).value().into();
                reply.reply_pointer = fields.reply_pointer.read(cx).value().into();
            }
            match &mut step.action {
                StepAction::ModbusWriteReadback{value}=>*value=fields.scope.read(cx).value().to_string(),
                StepAction::GrpcInputStream{messages,responses}=>{*messages=fields.messages.read(cx).current(cx)?;*responses=fields.lifetime.read(cx).value().parse().map_err(|_|"Expected 1-100 replies")?;},
                StepAction::TcpExchange{reply}|StepAction::SerialExchange{reply}=>*reply=fields.framing.read(cx).current(cx)?,
                StepAction::CoapExchange {code} => *code = fields.scope.read(cx).value().trim().to_string(),
                StepAction::OpcUaNotifications { observations } => {
                    *observations = fields
                        .lifetime
                        .read(cx)
                        .value()
                        .parse()
                        .map_err(|_| "Observations must be 1-100")?;
                }
                StepAction::GraphqlSubscription { messages }
                | StepAction::GrpcServerStream { messages } => {
                    *messages = fields
                        .lifetime
                        .read(cx)
                        .value()
                        .parse()
                        .map_err(|_| "Message count must be 1-100")?;
                }
                StepAction::SocketIoAck { timeout_ms } => {
                    *timeout_ms = fields
                        .lifetime
                        .read(cx)
                        .value()
                        .parse()
                        .map_err(|_| "ACK timeout must be milliseconds")?
                }
                StepAction::SocketIoEvent(reply) => {
                    reply.event = fields.reply_topic.read(cx).value().trim().into();
                    reply.command_pointer = fields.command_pointer.read(cx).value().into();
                    reply.reply_pointer = fields.reply_pointer.read(cx).value().into();
                }
                StepAction::SseListen(listen) => {
                    listen.scope = fields.scope.read(cx).value().trim().into();
                    listen.lifetime_ms = fields
                        .lifetime
                        .read(cx)
                        .value()
                        .parse()
                        .map_err(|_| "Listener lifetime must be milliseconds")?;
                }
                StepAction::AwaitEvent(event) => {
                    event.scope = fields.scope.read(cx).value().trim().into();
                    event.pointer = fields.event_pointer.read(cx).value().into();
                    event.variable = fields.expected_variable.read(cx).value().trim().into();
                }
                StepAction::CloseListener { scope } => {
                    *scope = fields.scope.read(cx).value().trim().into()
                }
                _ => {}
            }
            step.bindings = fields.bindings.read(cx).current(cx)?;
            step.rules = fields.rules.read(cx).value(cx)?;
        }
        Ok(draft)
    }
    fn flush(&mut self, cx: &mut Context<Self>) -> bool {
        match self.current(cx) {
            Ok(draft) => {
                self.draft = draft;
                true
            }
            Err(error) => {
                self.error = Some(error);
                cx.notify();
                false
            }
        }
    }
    pub(super) fn has_unsaved_draft(&self, cx: &App) -> bool {
        self.current(cx).map_or(true, |mut draft| {
            if let Some(saved) = self.profiles.profiles.iter().find(|p| p.id == draft.id) {
                return saved != &draft;
            }
            draft.id = self.initial_draft.id;
            draft != self.initial_draft
        })
    }
    fn dirty(&self, cx: &App) -> bool {
        self.current(cx).map_or(true, |draft| {
            self.profiles.profiles.iter().find(|p| p.id == draft.id) != Some(&draft)
        })
    }
    fn select(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if !self.flush(cx) {
            return;
        }
        let Some(step) = self.draft.steps.get(index).cloned() else {
            return;
        };
        let protocol = self
            .catalog
            .requests
            .iter()
            .find(|r| Some(r.id) == step.saved_request())
            .map_or(
                if matches!(
                    step.source,
                    ScenarioSource::ModbusRead(_) | ScenarioSource::OpcUa(_) | ScenarioSource::PlcRead(_)
                ) {
                    RunProtocol::Industrial
                } else {
                    RunProtocol::Http
                },
                |r| r.protocol,
            );
        let choices = self
            .catalog
            .requests
            .iter()
            .filter(|r| {
                r.supported
                    || matches!(
                        r.protocol,
                        RunProtocol::Serial | RunProtocol::Tcp | RunProtocol::Udp | RunProtocol::Coap | RunProtocol::Sse
                            | RunProtocol::SocketIo
                            | RunProtocol::Graphql
                            | RunProtocol::Grpc
                    )
                    || Some(r.id) == step.saved_request()
            })
            .map(|r| RequestChoice {
                id: r.id,
                name: format!("{} / {}", r.protocol.label(), r.name),
            })
            .collect::<Vec<_>>();
        let request_index = choices
            .iter()
            .position(|r| Some(r.id) == step.saved_request());
        let plc=matches!(step.source,ScenarioSource::PlcRead(_));
        let opcua = matches!(step.source, ScenarioSource::OpcUa(_));
        let industrial = (!matches!(step.source, ScenarioSource::SavedRequest(_))).then(|| {
            cx.new(|cx|industrial_form::IndustrialForm::new(step.source.clone(),window,cx))
        });
        let name = cx.new(|cx| InputState::new(window, cx).default_value(step.name));
        let request =
            cx.new(|cx| SelectState::new(choices, request_index.map(IndexPath::new), window, cx));
        let action_choices = source_actions(protocol, &step.source);
        let action_index = action_choices
            .iter()
            .position(|s| *s == action_label(&step.action));
        let action = cx.new(|cx| {
            SelectState::new(
                action_choices.clone(),
                action_index.map(IndexPath::new),
                window,
                cx,
            )
        });
        let (topic, command_path, reply_path) = match &step.action {
            StepAction::MqttCommand(reply) => (
                reply.topic.as_str(),
                reply.command_pointer.as_str(),
                reply.reply_pointer.as_str(),
            ),
            StepAction::SocketIoEvent(reply) => (
                reply.event.as_str(),
                reply.command_pointer.as_str(),
                reply.reply_pointer.as_str(),
            ),
            _ if protocol == RunProtocol::SocketIo => ("", "/correlation_id", "/0/correlation_id"),
            _ => ("", "/correlation_id", "/correlation_id"),
        };
        let reply_topic = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("devices/replies/{{STEP_CORRELATION_ID}}")
                .default_value(topic)
        });
        let command_pointer = cx.new(|cx| InputState::new(window, cx).default_value(command_path));
        let reply_pointer = cx.new(|cx| InputState::new(window, cx).default_value(reply_path));
        let (scope_value, lifetime_value, pointer_value, variable_value) = match &step.action {
            StepAction::CoapExchange {code} => (code.as_str(),60000,"",""),
            StepAction::OpcUaNotifications { observations } => (
                "events",
                u64::from(*observations),
                "/values/0/value",
                "RUN_CORRELATION_ID",
            ),
            StepAction::GrpcInputStream {responses:messages,..} | StepAction::GraphqlSubscription { messages }
            | StepAction::GrpcServerStream { messages } => (
                "events",
                u64::from(*messages),
                "/correlation_id",
                "RUN_CORRELATION_ID",
            ),
            StepAction::SocketIoAck { timeout_ms } => (
                "events",
                *timeout_ms,
                "/correlation_id",
                "RUN_CORRELATION_ID",
            ),
            StepAction::SseListen(v) => (
                v.scope.as_str(),
                v.lifetime_ms,
                "/correlation_id",
                "RUN_CORRELATION_ID",
            ),
            StepAction::AwaitEvent(v) => (
                v.scope.as_str(),
                60000,
                v.pointer.as_str(),
                v.variable.as_str(),
            ),
            StepAction::CloseListener { scope } => (
                scope.as_str(),
                60000,
                "/correlation_id",
                "RUN_CORRELATION_ID",
            ),
            _ => ("events", 60000, "/correlation_id", "RUN_CORRELATION_ID"),
        };
        let scope_value = if let StepAction::ModbusWriteReadback{value}=&step.action {value.clone()} else {scope_value.to_string()};
        let reply = match &step.action {StepAction::TcpExchange{reply}|StepAction::SerialExchange{reply}=>Some(reply),_=>None};
        let framing = cx.new(|cx| framing::FramingEditor::new(reply, window, cx));
        let input_messages = match &step.action {StepAction::GrpcInputStream{messages,..}=>messages.as_slice(),_=>&[]};
        let messages = cx.new(|cx| messages::MessageEditor::new(input_messages, window, cx));
        let scope = cx.new(|cx| InputState::new(window, cx).default_value(scope_value));
        let lifetime =
            cx.new(|cx| InputState::new(window, cx).default_value(lifetime_value.to_string()));
        let event_pointer = cx.new(|cx| InputState::new(window, cx).default_value(pointer_value));
        let expected_variable =
            cx.new(|cx| InputState::new(window, cx).default_value(variable_value));
        let bindings = cx.new(|cx| bindings::BindingsEditor::new(&step.bindings, window, cx));
        let rules =
            cx.new(|cx| rule_editor::RuleEditor::business(protocol, step.rules, window, cx));
        let mut subscriptions = vec![
            cx.subscribe(&scope, |_, _, _: &InputEvent, cx| cx.notify()),
            cx.subscribe(&lifetime, |_, _, _: &InputEvent, cx| cx.notify()),
            cx.subscribe(&event_pointer, |_, _, _: &InputEvent, cx| cx.notify()),
            cx.subscribe(&expected_variable, |_, _, _: &InputEvent, cx| cx.notify()),
            cx.subscribe(&reply_topic, |_, _, _: &InputEvent, cx| cx.notify()),
            cx.subscribe(&command_pointer, |_, _, _: &InputEvent, cx| cx.notify()),
            cx.subscribe(&reply_pointer, |_, _, _: &InputEvent, cx| cx.notify()),
            cx.subscribe(&name, |_, _, _: &InputEvent, cx| cx.notify()),
            cx.observe(&bindings, |_, _, cx| cx.notify()),
            cx.observe(&framing, |_, _, cx| cx.notify()),
            cx.observe(&messages, |_, _, cx| cx.notify()),
            cx.observe(&rules, |_, _, cx| cx.notify()),
            cx.subscribe_in(&action, window, |this, _, _: &SelectEvent<Vec<&'static str>>, window, cx| {
                this.reset_action_fields(window, cx);
                cx.notify()
            }),
            cx.subscribe_in(
                &request,
                window,
                |this, _, _: &SelectEvent<Vec<RequestChoice>>, window, cx| {
                    let Some(fields) = this.fields.as_ref() else {
                        return;
                    };
                    let id = fields.request.read(cx).selected_value().copied();
                    let protocol = this
                        .catalog
                        .requests
                        .iter()
                        .find(|r| Some(r.id) == id)
                        .map(|r| r.protocol);
                    if let Some(protocol) = protocol {
                        let action = fields.action.clone();
                        action.update(cx, |s, cx| {
                            let choices = actions(protocol);
                            let selected = (!choices.is_empty()).then(|| IndexPath::new(0));
                            s.set_items(choices, window, cx);
                            s.set_selected_index(selected, window, cx);
                        });
                        this.reset_action_fields(window, cx);
                    }
                    cx.notify();
                },
            ),
        ];
        if let Some(editor) = &industrial {
            subscriptions.push(cx.subscribe_in(editor, window, |this, editor, _: &industrial_form::Changed, window, cx| {
                if let Ok(source) = editor.read(cx).current(cx) {
                    let choices = source_actions(RunProtocol::Industrial, &source);
                    if let Some(fields) = this.fields.as_mut() {
                        if choices != fields.action_choices {
                            let previous = fields.action.read(cx).selected_value().copied();
                            let selected = previous.and_then(|label| choices.iter().position(|choice| *choice == label));
                            fields.action_choices = choices.clone();
                            fields.action.update(cx, |state,cx| {
                                state.set_items(choices, window, cx);
                                // Do not silently turn an unavailable write into a different action.
                                state.set_selected_index(selected.map(IndexPath::new), window, cx);
                            });
                        }
                    }
                }
                cx.notify();
            }));
        }
        self.selected = Some(index);
        self.fields = Some(StepFields {
            last_action: action_label(&step.action),
            action_choices,
            opcua,
            plc,
            industrial,
            name,
            request,
            action,
            bindings,
            framing,
            messages,
            reply_topic,
            command_pointer,
            reply_pointer,
            scope,
            lifetime,
            event_pointer,
            expected_variable,
            rules,
            _subscriptions: subscriptions,
        });
        cx.notify();
    }
    fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.flush(cx) || self.draft.steps.len() >= 100 {
            return;
        }
        let Some(request) = self.catalog.requests.iter().find(|r| {
            !actions(r.protocol).is_empty() && (r.supported
                || matches!(
                    r.protocol,
                    RunProtocol::Serial | RunProtocol::Tcp | RunProtocol::Udp | RunProtocol::Coap | RunProtocol::Sse
                        | RunProtocol::SocketIo
                        | RunProtocol::Graphql
                        | RunProtocol::Grpc
                ))
        }) else {
            self.error = Some("Save a supported request in this collection first".into());
            cx.notify();
            return;
        };
        self.draft.steps.push(ScenarioStep {
            id: StepId::new(),
            name: format!("Step {}", self.draft.steps.len() + 1),
            source: ScenarioSource::SavedRequest(request.id),
            action: action_value(actions(request.protocol)[0]).expect("catalog action"),
            bindings: vec![],
            rules: Default::default(),
        });
        self.select(self.draft.steps.len() - 1, window, cx);
    }
    fn add_plc(&mut self,window:&mut Window,cx:&mut Context<Self>) {
        if !self.flush(cx)||self.draft.steps.len()>=100{return;}
        self.draft.steps.push(ScenarioStep{id:StepId::new(),name:"Read PLC scalar".into(),source:ScenarioSource::PlcRead(Default::default()),action:StepAction::IndustrialRead,bindings:vec![],rules:Default::default()});
        self.select(self.draft.steps.len()-1,window,cx);
    }
    fn add_industrial(&mut self, opcua: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.flush(cx) || self.draft.steps.len() >= 100 {
            return;
        }
        self.draft.steps.push(ScenarioStep {
            id: StepId::new(),
            name: if opcua {
                "Read OPC UA nodes".into()
            } else {
                "Read Modbus point".into()
            },
            source: if opcua {
                ScenarioSource::OpcUa(Default::default())
            } else {
                ScenarioSource::ModbusRead(Default::default())
            },
            action: StepAction::IndustrialRead,
            bindings: vec![],
            rules: Default::default(),
        });
        self.select(self.draft.steps.len() - 1, window, cx);
    }
    pub(super) fn save(&mut self, cx: &mut Context<Self>) {
        if !self.flush(cx) {
            return;
        }
        if let Err(error) = self.draft.validate() {
            self.error = Some(error);
            cx.notify();
            return;
        }
        cx.emit(EditorEvent::Intent(Box::new(GuiIntent::SaveScenario {
            profile: self.draft.clone(),
            expected: self.profiles.revision,
        })));
        self.submitted = Some(self.draft.clone());
    }
    fn move_step(&mut self, down: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.flush(cx) {
            return;
        }
        if let Some(index) = self.selected {
            let next = if down {
                index.checked_add(1)
            } else {
                index.checked_sub(1)
            };
            if let Some(next) = next.filter(|i| *i < self.draft.steps.len()) {
                self.draft.steps.swap(index, next);
                self.fields = None;
                self.selected = None;
                self.select(next, window, cx);
            }
        }
    }
    fn duplicate_step(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.flush(cx) {
            return;
        }
        if let Some(index) = self.selected {
            let mut step = self.draft.steps[index].clone();
            step.id = StepId::new();
            self.draft.steps.insert(index + 1, step);
            self.select(index + 1, window, cx);
        }
    }
    fn reset_new_draft(&mut self) {
        self.draft = self.initial_draft.clone();
        self.draft.id = RunProfileId::new();
        self.delete_confirm = false;
    }
    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.choice.read(cx).selected_value().copied().flatten();
        if let Some(profile) = self
            .profiles
            .profiles
            .iter()
            .find(|p| Some(p.id) == id)
            .cloned()
        {
            self.draft = profile;
        } else {
            self.reset_new_draft();
        }
        self.restore_fields(window, cx);
    }
}


impl RustmanAppView {
    pub(super) fn apply_scenarios(
        &mut self,
        profiles: ScenarioProfiles,
        selected: Option<RunProfileId>,
        open: bool,
        cx: &mut Context<Self>,
    ) {
        let view = cx.entity();
        let handle = self.window_handle;
        cx.defer(move |cx| {
            let _ = cx.update_window(handle, move |_, window, cx| {
                view.update(cx, |this, cx| {
                    let Some(r) = this.runner.as_mut() else {
                        return;
                    };
                    if !open {
                        if let Some(editor) = &r.scenario_editor {
                            editor.update(cx, |editor, cx| {
                                editor.accept_profiles(profiles, selected, window, cx)
                            });
                        }
                        return;
                    }
                    let options = match parse_options(
                        &r.iterations.read(cx).value(),
                        &r.delay.read(cx).value(),
                        &r.timeout.read(cx).value(),
                        r.stop_on_failure,
                    ) {
                        Ok(v) => v,
                        Err(error) => {
                            this.set_local_error_message(error, cx);
                            return;
                        }
                    };
                    let environment = r.environment.read(cx).selected_value().copied().flatten();
                    let mut environments = vec![EnvironmentChoice {
                        id: None,
                        name: "No environment".into(),
                    }];
                    environments.extend(this.view.environments.iter().filter_map(|e| {
                        Some(EnvironmentChoice {
                            id: Some(e.id.parse().ok()?),
                            name: e.name.clone(),
                        })
                    }));
                    let fresh = r.scenario_editor.is_none();
                    let editor = if let Some(editor) = &r.scenario_editor {
                        editor.update(cx, |editor, _| editor.catalog = r.catalog.clone());
                        if !editor.read(cx).dirty(cx) {
                            editor.update(cx, |editor, cx| {
                                editor.accept_profiles(profiles, Some(editor.draft.id), window, cx)
                            });
                        }
                        editor.clone()
                    } else {
                        cx.new(|cx| ScenarioEditor::new(
                            r.catalog.clone(), profiles, options, environments, environment, window, cx,
                        ))
                    };
                    r.pane = RunnerPane::Scenario;
                    r.active = true;
                    r.scenario_editor = Some(editor.clone());
                    if fresh {
                    cx.observe(&editor, |_, _, cx| cx.notify()).detach();
                    cx.subscribe_in(
                        &editor,
                        window,
                        |this, _, event: &EditorEvent, _, cx| match event {
                            EditorEvent::Import => { this.prompt_scenario_bundle(None, cx); }
                            EditorEvent::Export(id) => { this.prompt_scenario_bundle(Some(*id), cx); }
                            EditorEvent::Intent(intent) => {
                                this.queue_gui_intent((**intent).clone(), cx);
                            }
                            EditorEvent::Run(id, prompt) => {
                                if this.queue_gui_intent(
                                    GuiIntent::StartScenario {
                                        id: *id,
                                        inputs: Default::default(),
                                        prompt_inputs: *prompt,
                                        write_review:None,
                                    },
                                    cx,
                                ) {
                                    if let Some(r) = this.runner.as_mut() { r.pane = RunnerPane::Results; }
                                    cx.notify();
                                }
                            }
                            EditorEvent::LastReport => {
                                if this.queue_gui_intent(GuiIntent::LoadScenarioReport, cx) {
                                    if let Some(r) = this.runner.as_mut() { r.pane = RunnerPane::Results; }
                                    cx.notify();
                                }
                            }
                        },
                    )
                    .detach();
                    }
                    let focus = editor.read(cx).name.read(cx).focus_handle(cx);
                    focus.focus(window, cx);
                    cx.notify();
                });
            });
        });
    }
}
