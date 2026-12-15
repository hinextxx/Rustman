use std::collections::HashMap;

use rustman_application::{
    desktop_workspace::{DesktopWorkspaceProjection, OpenRequestProjection},
    domain::{
        request::{
            HeaderAuthKind, HttpMethod, ProtocolDefinition, RequestDefinition, SecretInput,
        },
        RequestId,
    },
    workspace::WorkspaceRequest,
};

use crate::gui::snapshot::{
    AuthorizationItem, CollectionItem, EnvironmentItem, EnvironmentValueItem, GuiSnapshot,
    HistoryItem, KeyValueItem, RequestBodyItem, RequestItem, RequestSettingsItem, SidebarSnapshot,
    StatusSnapshot,
};

use super::{NativeGuiController, NativeGuiSelection, NativeRequestRuntime, NativeRuntimeMap};
use crate::gui::update::GuiUpdate;

impl NativeGuiController {
    pub(super) async fn publish_snapshot(&mut self) {
        if let Some(id) = self
            .selection
            .request_id
            .as_deref()
            .and_then(|id| id.parse().ok())
        {
            self.retention.enforce(&mut self.runtimes, id);
        }
        // Reserve delivery capacity before cloning a potentially large workspace response.
        let Ok(permit) = self.tx.clone().reserve_owned().await else {
            return;
        };
        match self.workspace.navigation_projection().await {
            Ok(workspace) => {
                let mut snapshot = build_snapshot(&workspace, &self.selection, &self.runtimes);
                for opened in &workspace.open_requests {
                    if let Ok(authoring) = self.workspace.request_authoring(opened.request_id) {
                        snapshot.request_authoring.insert(opened.request_id.to_string(), authoring);
                    }
                }
                if workspace.workspace.workspace.value.network.is_none() {
                    snapshot.network.http_proxy = self
                        .preparation_options
                        .http_proxy
                        .clone()
                        .unwrap_or_default();
                    snapshot.network.https_proxy = self
                        .preparation_options
                        .https_proxy
                        .clone()
                        .unwrap_or_default();
                }
                snapshot.refreshable_oauth =
                    self.preparation_options.authentication.refreshable_oauth();
                snapshot.oauth_statuses = self.preparation_options.authentication.oauth_statuses();
                snapshot.pending_oauth = self.oauth_job.as_ref().map(|job| job.id);
                snapshot.available_credentials = self
                    .preparation_options
                    .authentication
                    .available_credentials();
                self.selection.collection_id = snapshot.sidebar.selected_collection_id.clone();
                self.selection.request_id = snapshot.sidebar.selected_request_id.clone();
                self.selection.environment_id = snapshot.selected_environment_id.clone();
                permit.send(GuiUpdate::Snapshot(Box::new(snapshot)));
            }
            Err(error) => {
                let message = error.to_string();
                self.selection.last_error = Some(message.clone());
                permit.send(GuiUpdate::Feedback(crate::gui::update::ActionFeedback::error(message)));
            }
        }
        if self.history_dirty {
            self.history_dirty = false;
            let result = self.workspace.history_page(&self.history_filter, self.history_cursor.clone()).await.map_err(|e| e.to_string());
            let _ = self.tx.send(GuiUpdate::HistoryPage { filter: self.history_filter.clone(), after: self.history_cursor.clone(), result }).await;
        }
    }
}

pub(crate) fn build_snapshot(
    projection: &DesktopWorkspaceProjection,
    selection: &NativeGuiSelection,
    runtimes: &NativeRuntimeMap,
) -> GuiSnapshot {
    let open: HashMap<RequestId, &OpenRequestProjection> = projection
        .open_requests
        .iter()
        .map(|request| (request.request_id, request))
        .collect();
    let project_saved_request = |request: &WorkspaceRequest| {
        let request_id = request.saved.request_id;
        open.get(&request_id).map_or_else(
            || {
                request_item(
                    request_id,
                    &request.saved.definition,
                    false,
                    runtimes.get(&request_id),
                )
            },
            |opened| {
                request_item(
                    request_id,
                    &opened.definition,
                    opened.is_dirty,
                    runtimes.get(&request_id),
                )
            },
        )
    };
    let mut collections = projection
        .workspace
        .collections
        .iter()
        .map(|collection| CollectionItem {
            id: collection.value.id.to_string(),
            parent_id: collection.value.parent_id.map(|id| id.to_string()),
            name: collection.value.name.clone(),
            requests: projection
                .workspace
                .requests
                .iter()
                .filter(|request| request.collection_id == Some(collection.value.id))
                .map(&project_saved_request)
                .collect(),
        })
        .collect::<Vec<_>>();
    collections.sort_by(|left, right| left.name.cmp(&right.name));
    for collection in &mut collections {
        collection
            .requests
            .sort_by(|left, right| left.name.cmp(&right.name));
    }
    let mut root_requests = projection
        .workspace
        .requests
        .iter()
        .filter(|request| request.collection_id.is_none())
        .map(&project_saved_request)
        .collect::<Vec<_>>();
    root_requests.sort_by(|left, right| left.name.cmp(&right.name));

    let requests = projection
        .open_requests
        .iter()
        .map(|opened| {
            request_item(
                opened.request_id,
                &opened.definition,
                opened.is_dirty,
                runtimes.get(&opened.request_id),
            )
        })
        .collect::<Vec<_>>();
    let selected_request_id = normalize_request_selection(
        selection.request_id.as_deref(),
        &requests,
        projection.desktop.value.active_request,
    );
    let selected_collection_id = normalize_collection_selection(
        selection.collection_id.as_deref(),
        selected_request_id.as_deref(),
        &collections,
        &root_requests,
    );
    let environments = projection
        .workspace
        .environments
        .iter()
        .map(|environment| EnvironmentItem {
            id: environment.value.id.to_string(),
            name: environment.value.name.clone(),
            values: environment
                .value
                .entries
                .iter()
                .map(|entry| EnvironmentValueItem {
                    id: entry.id.to_string(),
                    key: entry.key.clone(),
                    value: entry.value.clone(),
                })
                .collect(),
        })
        .collect::<Vec<_>>();
    let selected_environment_id = normalize_environment_selection(
        selection.environment_id.as_deref(),
        projection
            .workspace
            .workspace
            .value
            .selected_environment
            .map(|id| id.to_string())
            .as_deref(),
        &environments,
    );
    let response = selected_request_id
        .as_deref()
        .and_then(|id| id.parse::<RequestId>().ok())
        .and_then(|id| runtimes.get(&id))
        .map(|runtime| runtime.response.clone())
        .unwrap_or_default();

    GuiSnapshot {
        environment_documents: projection.workspace.environments.iter().map(|environment| (environment.value.id.to_string(), environment.clone())).collect(),
        request_authoring: Default::default(),
        available_credentials: Default::default(),
        oauth_statuses: Default::default(),
        refreshable_oauth: Default::default(),
        pending_oauth: None,
        tls_profiles: projection.workspace.workspace.value.tls_profiles.clone(),
        network: projection
            .workspace
            .workspace
            .value
            .network
            .clone()
            .unwrap_or_default(),
        sidebar: SidebarSnapshot {
            collections,
            root_requests,
            selected_collection_id,
            requests,
            selected_request_id,
        },
        response,
        status: StatusSnapshot {
            is_busy: runtimes.values().any(|runtime| runtime.is_pending),
            last_error: selection.last_error.clone(),
        },
        environments,
        selected_environment_id,
        history: projection
            .workspace
            .history
            .iter()
            .map(|entry| history_item(&entry.value))
            .collect(),
    }
}

fn request_item(
    request_id: RequestId,
    definition: &RequestDefinition,
    is_dirty: bool,
    runtime: Option<&NativeRequestRuntime>,
) -> RequestItem {
    let runtime = runtime.cloned().unwrap_or_default();
    let rows = |items: &[rustman_application::domain::request::InputRow]| {
        items
            .iter()
            .map(|item| KeyValueItem {
                key: item.key.clone(),
                value: item.value.clone(),
                enabled: item.enabled,
            })
            .collect()
    };
    let (
        method,
        url,
        params,
        headers,
        body,
        auth,
        scripts,
        settings,
        ws_message_type,
        ws_message_content,
    ) = match &definition.protocol {
        ProtocolDefinition::Http(http) => (
            http_method(http.method).into(),
            http.url.clone(),
            rows(&http.parameters),
            rows(&http.headers),
            RequestBodyItem::from(&http.body),
            AuthorizationItem::from(&http.auth),
            (http.scripts.before.clone(), http.scripts.after.clone()),
            RequestSettingsItem::from(&http.policy),
            None,
            None,
        ),
        ProtocolDefinition::Websocket(websocket) => {
            let message_type = rustman_application::websocket_payload::frame(&websocket.payload).into();
            let (_, content) = rustman_application::websocket_payload::hydrate(websocket);
            (
                "WS".into(),
                websocket.url.clone(),
                rows(&websocket.parameters),
                rows(&websocket.headers),
                RequestBodyItem::None,
                AuthorizationItem::from(&websocket.auth),
                (
                    websocket.scripts.before.clone(),
                    websocket.scripts.after.clone(),
                ),
                RequestSettingsItem::from(&websocket.policy),
                Some(message_type),
                Some(content),
            )
        }
        ProtocolDefinition::Graphql(graphql) => (
            "GRAPHQL".into(),
            graphql.url.clone(),
            Vec::new(),
            rows(&graphql.headers),
            RequestBodyItem::Raw(graphql.query.clone()),
            graphql_authorization(graphql),
            (None, None),
            RequestSettingsItem::default(),
            None,
            None,
        ),
        ProtocolDefinition::Serial(serial) => empty_protocol_item("SERIAL", &serial.port.device),
        ProtocolDefinition::Industrial(input) => empty_protocol_item("INDUSTRIAL", input.host()),
        ProtocolDefinition::Coap(coap) => empty_protocol_item("COAP", &coap.url),
        ProtocolDefinition::Nats(nats) => empty_protocol_item("NATS", &nats.endpoint),
        ProtocolDefinition::Redis(redis) => empty_protocol_item("REDIS", &redis.endpoint),
        ProtocolDefinition::Grpc(grpc) => empty_protocol_item("GRPC", &grpc.endpoint),
        ProtocolDefinition::Sse(sse) => empty_protocol_item("SSE", &sse.url),
        ProtocolDefinition::SocketIo(socketio) => empty_protocol_item("SOCKET.IO", &socketio.url),
        ProtocolDefinition::Mqtt(mqtt) => empty_protocol_item("MQTT", &mqtt.url),
        ProtocolDefinition::Tcp(socket) => empty_protocol_item("TCP", &socket.address),
        ProtocolDefinition::Udp(socket) => empty_protocol_item("UDP", &socket.address),
    };
    RequestItem {
        id: request_id.to_string(),
        name: definition.name.clone(),
        definition: definition.clone(),
        url,
        method,
        is_dirty,
        is_pending: runtime.is_pending,
        params,
        headers,
        body,
        auth,
        pre_request_script: scripts.0,
        post_request_script: scripts.1,
        settings,
        ws_message_type,
        ws_message_content,
        ws_is_connected: runtime.ws_is_connected,
        ws_messages: runtime.ws_messages,
    }
}

type ProtocolItem = (
    String,
    String,
    Vec<KeyValueItem>,
    Vec<KeyValueItem>,
    RequestBodyItem,
    AuthorizationItem,
    (Option<String>, Option<String>),
    RequestSettingsItem,
    Option<String>,
    Option<String>,
);

fn empty_protocol_item(method: &str, url: &str) -> ProtocolItem {
    (
        method.into(),
        url.into(),
        Vec::new(),
        Vec::new(),
        RequestBodyItem::None,
        AuthorizationItem::None,
        (None, None),
        RequestSettingsItem::default(),
        None,
        None,
    )
}

fn http_method(method: HttpMethod) -> &'static str {
    match method {
        HttpMethod::Get => "GET",
        HttpMethod::Post => "POST",
        HttpMethod::Put => "PUT",
        HttpMethod::Patch => "PATCH",
        HttpMethod::Delete => "DELETE",
        HttpMethod::Options => "OPTIONS",
        HttpMethod::Head => "HEAD",
        HttpMethod::Trace => "TRACE",
        HttpMethod::Connect => "CONNECT",
    }
}

fn graphql_authorization(
    graphql: &rustman_application::domain::request::GraphqlDefinition,
) -> AuthorizationItem {
    if !graphql.auth.enabled {
        return AuthorizationItem::None;
    }
    match graphql.auth.kind {
        HeaderAuthKind::None => AuthorizationItem::None,
        HeaderAuthKind::Basic => AuthorizationItem::Basic {
            username: graphql.auth.username.clone(),
            password: known_secret(&graphql.auth.password),
        },
        HeaderAuthKind::Bearer | HeaderAuthKind::ApiKey => AuthorizationItem::Bearer {
            token: known_secret(&graphql.auth.token),
        },
    }
}

fn known_secret(secret: &SecretInput) -> String {
    secret.value().unwrap_or_default().into()
}

fn history_item(entry: &rustman_application::domain::history::HistoryEntry) -> HistoryItem {
    let (method, url) = match &entry.request.protocol {
        ProtocolDefinition::Http(http) => (http_method(http.method).into(), http.url.clone()),
        ProtocolDefinition::Websocket(websocket) => ("WS".into(), websocket.url.clone()),
        ProtocolDefinition::Graphql(graphql) => ("GRAPHQL".into(), graphql.url.clone()),
        ProtocolDefinition::Sse(sse) => ("SSE".into(), sse.url.clone()),
        ProtocolDefinition::SocketIo(socketio) => ("SOCKET.IO".into(), socketio.url.clone()),
        ProtocolDefinition::Mqtt(mqtt) => ("MQTT".into(), mqtt.url.clone()),
        ProtocolDefinition::Tcp(socket) => ("TCP".into(), socket.address.clone()),
        ProtocolDefinition::Udp(socket) => ("UDP".into(), socket.address.clone()),
        ProtocolDefinition::Serial(serial) => ("SERIAL".into(), serial.port.device.clone()),
        ProtocolDefinition::Industrial(input) => ("INDUSTRIAL".into(),input.host().into()),
        ProtocolDefinition::Coap(coap) => ("COAP".into(), coap.url.clone()),
        ProtocolDefinition::Nats(nats) => ("NATS".into(), nats.endpoint.clone()),
        ProtocolDefinition::Redis(redis) => ("REDIS".into(), redis.endpoint.clone()),
        ProtocolDefinition::Grpc(grpc) => ("GRPC".into(), grpc.endpoint.clone()),
    };
    HistoryItem {
        id: entry.id.to_string(),
        method,
        url,
        status_code: entry.status_text.clone(),
        duration: entry.duration_text.clone(),
        starred: entry.starred,
        group: "Native".into(),
    }
}

fn normalize_request_selection(
    selected: Option<&str>,
    requests: &[RequestItem],
    active: Option<RequestId>,
) -> Option<String> {
    selected
        .filter(|selected| requests.iter().any(|request| request.id == *selected))
        .map(str::to_owned)
        .or_else(|| {
            active
                .map(|id| id.to_string())
                .filter(|active| requests.iter().any(|request| &request.id == active))
        })
        .or_else(|| requests.first().map(|request| request.id.clone()))
}

fn normalize_collection_selection(
    selected: Option<&str>,
    selected_request: Option<&str>,
    collections: &[CollectionItem],
    root_requests: &[RequestItem],
) -> Option<String> {
    let selected = selected
        .filter(|selected| {
            collections
                .iter()
                .any(|collection| collection.id == *selected)
        })
        .map(str::to_owned);
    if selected.is_some() {
        return selected;
    }
    if let Some(request_id) = selected_request {
        if root_requests.iter().any(|request| request.id == request_id) {
            return None;
        }
        return collections.iter().find_map(|collection| {
            collection
                .requests
                .iter()
                .any(|request| request.id == request_id)
                .then(|| collection.id.clone())
        });
    }
    collections.first().map(|collection| collection.id.clone())
}

fn normalize_environment_selection(
    selected: Option<&str>,
    persisted: Option<&str>,
    environments: &[EnvironmentItem],
) -> Option<String> {
    selected
        .filter(|selected| {
            environments
                .iter()
                .any(|environment| environment.id == *selected)
        })
        .or_else(|| {
            persisted.filter(|persisted| {
                environments
                    .iter()
                    .any(|environment| environment.id == *persisted)
            })
        })
        .map(str::to_owned)
}
