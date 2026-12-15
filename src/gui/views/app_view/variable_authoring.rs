//! Declarative endpoint inspection; never prepares security or executes scripts.
mod inspection;
use super::*;
use gpui_kit::component::{
    Disableable, WindowExt as _,
    list::{List, ListDelegate, ListItem, ListState},
};

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Endpoint {
    Rest,
    Graphql,
    Grpc,
    Realtime(RealtimeMode),
}

impl Endpoint {
    fn input(self, view: &RustmanAppView, cx: &App) -> Option<Entity<InputState>> {
        Some(match self {
            Self::Rest => view.rest.url_input.clone(),
            Self::Graphql => view.graphql.url_input.clone(),
            Self::Grpc => view.grpc.read(cx).endpoint_input(),
            Self::Realtime(mode) => match mode {
                RealtimeMode::WebSocket => view.realtime.websocket_url_input.clone(),
                RealtimeMode::Sse => view.realtime.sse_url_input.clone(),
                RealtimeMode::SocketIo => view.realtime.socketio_url_input.clone(),
                RealtimeMode::Mqtt => view.realtime.mqtt_url_input.clone(),
                RealtimeMode::Tcp => view.realtime.tcp.address.clone(),
                RealtimeMode::Udp => view.realtime.udp.address.clone(),
                RealtimeMode::Nats => view.nats.read(cx).url.clone(),
                RealtimeMode::Redis => view.redis.read(cx).url.clone(),
                // These editors do not currently resolve endpoint templates.
                RealtimeMode::Serial | RealtimeMode::Coap => return None,
            },
        })
    }
    fn request_id(self, view: &RustmanAppView, cx: &App) -> Option<String> {
        match self {
            Self::Rest => Some(view.rest.editor_request_id.clone()),
            Self::Graphql => view.graphql.drafts.get(view.graphql.active_draft_index)
                .and_then(|d| d.request_id.clone()),
            Self::Grpc => view.grpc.read(cx).request_id().cloned(),
            Self::Realtime(mode) => view.realtime_editor_request_id(mode, cx),
        }
    }
    fn identity(self, view: &RustmanAppView, cx: &App) -> String {
        format!("{:?}:{}", self.request_id(view, cx),
            if self == Self::Graphql { view.graphql.active_draft_index } else { 0 })
    }
    fn editable(self, view: &RustmanAppView, cx: &App) -> bool {
        if view.workspaces.frozen || view.workspaces.recovery { return false; }
        match self {
            Self::Rest => view.active_module == AppModule::Rest,
            Self::Graphql => view.active_module == AppModule::Graphql
                && view.graphql.connection_state == ConnectionState::Disconnected,
            Self::Grpc => view.active_module == AppModule::Grpc && view.grpc.read(cx).endpoint_editable(),
            Self::Realtime(mode) => view.active_module == AppModule::Realtime
                && view.realtime.mode == mode && !view.realtime_editor_busy(mode, cx)
                && (mode != RealtimeMode::WebSocket || self.request_id(view, cx).is_some())
                && self.input(view, cx).is_some(),
        }
    }
    fn rows(self, view: &RustmanAppView, cx: &Context<RustmanAppView>) -> Vec<KeyValueItem> {
        if self == Self::Rest { return view.collect_key_value_items(KeyValueKind::Variables, cx); }
        self.request_id(view, cx)
            .and_then(|id| view.snapshot.sidebar.requests.iter().find(|r| r.id == id))
            .map(|r| r.definition.variables.iter().map(|row| KeyValueItem {
                key: row.key.clone(), value: row.value.clone(), enabled: row.enabled,
            }).collect()).unwrap_or_default()
    }
}

// Private, dialog-lifetime equality fence. Values are never indexed, rendered or persisted.
#[derive(PartialEq)]
struct ContextIdentity {
    workspace: Option<(rustman_application::domain::WorkspaceId, std::path::PathBuf)>,
    environment: Option<(String, Vec<(String, String)>)>,
    rows: Vec<KeyValueItem>,
    environment_revision: Option<rustman_application::records::RecordRevision>,
}
impl ContextIdentity {
    fn capture(view: &RustmanAppView, endpoint: Endpoint, cx: &Context<RustmanAppView>) -> Self {
        Self {
            environment_revision: view.view.selected_environment().and_then(|env| view.snapshot.environment_documents.get(&env.id)).map(|env| env.revision),
            workspace: view.workspaces.identity(),
            environment: view.view.selected_environment().map(|env| (env.id.clone(),
                env.values.iter().map(|r| (r.key.clone(), r.value.clone())).collect())),
            rows: endpoint.rows(view, cx),
        }
    }
}

struct VariableList {
    view: WeakEntity<RustmanAppView>,
    endpoint: Endpoint,
    identity: String,
    context: ContextIdentity,
    original: String,
    selection: std::ops::Range<usize>,
    names: Vec<(String, &'static str)>,
    matches: Vec<usize>,
    selected: Option<IndexPath>,
}

impl ListDelegate for VariableList {
    type Item = ListItem;
    fn items_count(&self, _: usize, _: &App) -> usize {
        self.matches.len()
    }
    fn perform_search(
        &mut self,
        query: &str,
        _: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) -> Task<()> {
        let query = query.chars().take(256).collect::<String>().to_lowercase();
        self.matches = self
            .names
            .iter()
            .enumerate()
            .filter(|(_, (name, _))| name.to_lowercase().contains(&query))
            .map(|(index, _)| index)
            .take(100)
            .collect();
        cx.notify();
        Task::ready(())
    }
    fn set_selected_index(
        &mut self,
        selected: Option<IndexPath>,
        _: &mut Window,
        _: &mut Context<ListState<Self>>,
    ) {
        self.selected = selected;
    }
    fn render_item(
        &mut self,
        index: IndexPath,
        _: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) -> Option<ListItem> {
        let (name, origin) = self.names.get(*self.matches.get(index.row)?)?;
        Some(
            ListItem::new(("variable-choice", index.row)).child(
                h_flex()
                    .gap_2()
                    .min_w_0()
                    .child(div().flex_1().truncate().child(format!("{{{{{name}}}}}")))
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(*origin),
                    ),
            ),
        )
    }
    fn render_empty(
        &mut self,
        _: &mut Window,
        _: &mut Context<ListState<Self>>,
    ) -> impl IntoElement {
        centered_content("variable-empty", "No matching variable names")
    }
    fn confirm(&mut self, _: bool, window: &mut Window, cx: &mut Context<ListState<Self>>) {
        let Some((name, _)) = self
            .selected
            .and_then(|i| self.matches.get(i.row))
            .and_then(|i| self.names.get(*i))
            .cloned()
        else {
            return;
        };
        window.close_dialog(cx);
        let _ = self.view.update(cx, |view, cx| {
            let Some(input) = self.endpoint.input(view, cx) else { return; };
            if !self.endpoint.editable(view, cx)
                || self.endpoint.identity(view, cx) != self.identity
                || ContextIdentity::capture(view, self.endpoint, cx) != self.context
                || input.read(cx).value().as_ref() != self.original
            {
                view.set_local_error_message(
                    "The endpoint or variable context changed; reopen suggestions",
                    cx,
                );
                return;
            }
            input.update(cx, |state, cx| {
                state.set_selected_range(self.selection.clone(), cx);
                state.replace(format!("{{{{{name}}}}}"), window, cx);
                state.focus(window, cx);
            });
            match self.endpoint {
                Endpoint::Rest => {
                    view.queue_gui_intent(
                        GuiIntent::SetRequestUrl {
                            request_id: view.rest.active_request_id.clone(),
                            url: input.read(cx).value().to_string(),
                        },
                        cx,
                    );
                }
                Endpoint::Graphql => { view.queue_active_graphql_update(cx); }
                Endpoint::Realtime(RealtimeMode::WebSocket) => {
                    view.queue_gui_intent(GuiIntent::SetRequestUrl {
                        request_id: view.rest.active_request_id.clone(),
                        url: input.read(cx).value().to_string(),
                    }, cx);
                }
                // Existing input subscriptions own draft updates and schema invalidation.
                Endpoint::Grpc | Endpoint::Realtime(_) => {}
            }
            cx.notify();
        });
    }
    fn cancel(&mut self, window: &mut Window, cx: &mut Context<ListState<Self>>) {
        window.close_dialog(cx);
    }
}

impl RustmanAppView {
    pub(super) fn endpoint_variables_button(&self, endpoint: Endpoint, cx: &Context<Self>) -> Button {
        Button::new("endpoint-variables").ghost().label("{ }")
            .accessibility_label(tr("Endpoint variables"))
            .tooltip("Insert variable names into the endpoint without executing a request")
            .disabled(!endpoint.editable(self, cx))
            .on_click(cx.listener(move |this, _, window, cx| this.open_endpoint_variables(endpoint, window, cx)))
    }

    pub(super) fn open_endpoint_variables(
        &mut self,
        endpoint: Endpoint,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !endpoint.editable(self, cx) {
            return;
        }
        let Some(input) = endpoint.input(self, cx) else { return; };
        let original = input.read(cx).value().to_string();
        let selection = input.read(cx).selected_range();
        let context_identity = ContextIdentity::capture(self, endpoint, cx);
        let rows = &context_identity.rows;
        let context = self.environment_context().with_precedence(
            rows.iter()
                .filter(|r| r.enabled)
                .map(|r| (r.key.as_str(), r.value.as_str())),
        );
        let inspection = match context.unresolved_variables(&original) {
            Ok(names) if names.is_empty() => {
                "No unresolved endpoint references in the current declarative context.".into()
            }
            Ok(names) => format!(
                "Unresolved: {}{}",
                names
                    .iter()
                    .take(20)
                    .map(|n| n.chars().take(128).collect::<String>())
                    .collect::<Vec<_>>()
                    .join(", "),
                if names.len() > 20 { " (first 20)" } else { "" }
            ),
            Err(error) => error.to_string().chars().take(512).collect(),
        };
        let mut names: Vec<_> = context
            .variable_names()
            .map(|name| {
                let origin = if rows.iter().any(|r| r.enabled && r.key.trim() == name) {
                    "Request"
                } else if self
                    .view
                    .selected_environment()
                    .is_some_and(|env| view_environment_has_enabled_name(self, env, name))
                {
                    "Environment"
                } else {
                    "Dynamic"
                };
                (name.to_owned(), origin)
            })
            .collect();
        names.sort_by(|a, b| a.0.cmp(&b.0));
        names.truncate(10_000);
        let matches = (0..names.len().min(100)).collect();
        let delegate = VariableList {
            view: cx.entity().downgrade(),
            endpoint,
            identity: endpoint.identity(self, cx),
            context: context_identity,
            original,
            selection,
            names,
            matches,
            selected: None,
        };
        let list = cx.new(|cx| {
            let mut state = ListState::new(delegate, window, cx).searchable(true);
            state.set_selected_index(Some(IndexPath::default()), window, cx);
            state
        });
        let inspect = cx.entity().downgrade();
        self.open_deferred_dialog_with_focus(Some(list.focus_handle(cx)),cx,move |dialog,window,_| {
            let layout = ui_layout::DialogLayout::new(window.viewport_size(),px(660.));
            let inspect = inspect.clone();
            layout.frame(dialog).title(tr("Endpoint variables"))
                .child(inspection.clone())
                .child("Insert at the selection. Request > environment > dynamic. Names only; no script execution or final wire preview. First 100 matches.")
                .child(Button::new("inspect-variable-context").small().label(tr("Inspect variable context")).on_click(move |_, _, cx| {
                    let _ = inspect.update(cx, |view, cx| view.open_variable_inspection(endpoint, cx));
                }))
                .child(layout.pane(px(300.)).child(List::new(&list).search_placeholder(tr("Find a variable...")).h_full()))
        });
    }
}

fn view_environment_has_enabled_name(view: &RustmanAppView, environment: &ViewEnvironment, name: &str) -> bool {
    view.snapshot.environment_documents.get(&environment.id).map_or_else(
        || environment.values.iter().any(|row| row.key.trim() == name),
        |environment| environment.value.entries.iter().any(|row| row.enabled && row.key.trim() == name),
    )
}
