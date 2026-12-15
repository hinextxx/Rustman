use std::collections::HashMap;

use crate::gui::snapshot::{
    CollectionItem as SnapshotCollection, DRAFT_REQUEST_ID,
    EnvironmentItem as SnapshotEnvironment,
    EnvironmentValueItem as SnapshotEnvironmentValue, GuiSnapshot,
    HistoryItem as SnapshotHistoryItem,
    KeyValueItem as SnapshotKeyValue, RequestBodyItem as SnapshotBody,
    RequestItem as SnapshotRequest, RequestSettingsItem,
};
use crate::gui::snapshot::AuthorizationItem;
use crate::gui::APP_DISPLAY_NAME;
use rustman_application::domain::request::{ProtocolDefinition, RequestDefinition};

#[derive(Clone)]
pub struct ViewState {
    pub workspace_name: String,
    pub request_tabs: Vec<ViewRequestTab>,
    pub requests: Vec<ViewRequest>,
    pub collections: Vec<ViewCollectionNode>,
    pub history_groups: Vec<ViewHistoryGroup>,
    pub environments: Vec<ViewEnvironment>,
    pub selected_environment_id: Option<String>,
    pub response: ViewResponse,
}

#[derive(Clone)]
pub struct ViewRequestTab {
    pub id: String,
    pub title: String,
    pub is_dirty: bool,
    default_title: bool,
}

impl ViewRequestTab {
    pub(super) fn display_title(&self) -> &str {
        if self.default_title {
            super::tr(&self.title)
        } else {
            &self.title
        }
    }
}

#[derive(Clone)]
pub struct ViewRequest {
    pub id: String,
    pub name: String,
    pub definition: RequestDefinition,
    pub url: String,
    pub method: String,
    pub is_dirty: bool,
    pub is_pending: bool,
    pub params: Vec<ViewKeyValue>,
    pub headers: Vec<ViewKeyValue>,
    pub body: ViewBody,
    pub auth: AuthorizationItem,
    pub pre_request_script: String,
    pub post_request_script: String,
    pub settings: RequestSettingsItem,
    pub ws_message_type: Option<String>,
    pub ws_message_content: Option<String>,
    pub ws_is_connected: bool,
    pub ws_messages: Vec<ViewWsMessage>,
}

#[derive(Clone)]
pub struct ViewWsMessage {
    pub timestamp: String,
    pub sender: String,
    pub content: String,
    pub frame_type: String,
    pub payload_size: usize,
    pub bytes: Option<std::sync::Arc<[u8]>>,
}

#[derive(Clone)]
pub struct ViewKeyValue {
    pub key: String,
    pub value: String,
    pub enabled: bool,
}

#[derive(Clone)]
pub enum ViewBody {
    None,
    MultipartParts(Vec<rustman_application::domain::request::MultipartPart>),
    Multipart(Vec<ViewKeyValue>),
    Form(Vec<ViewKeyValue>),
    File(String),
    Raw(String),
    Json(String),
    Xml(String),
    Html(String),
    Javascript(String),
}

impl ViewBody {
    pub fn kind_label(&self) -> &'static str {
        match self {
            Self::None => "None",
            Self::Multipart(_) | Self::MultipartParts(_) => "Multipart",
            Self::Form(_) => "Form",
            Self::File(_) => "File",
            Self::Raw(_) => "Raw",
            Self::Json(_) => "JSON",
            Self::Xml(_) => "XML",
            Self::Html(_) => "HTML",
            Self::Javascript(_) => "JavaScript",
        }
    }

    pub fn text_value(&self) -> Option<&str> {
        match self {
            Self::File(value)
            | Self::Raw(value)
            | Self::Json(value)
            | Self::Xml(value)
            | Self::Html(value)
            | Self::Javascript(value) => Some(value),
            Self::None | Self::Multipart(_) | Self::MultipartParts(_) | Self::Form(_) => None,
        }
    }

    pub fn form_rows(&self) -> Option<&[ViewKeyValue]> {
        match self {
            Self::Multipart(rows) | Self::Form(rows) => Some(rows),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ViewCollectionNode {
    Folder {
        id: String,
        name: String,
        children: Vec<ViewCollectionNode>,
    },
    Request {
        id: String,
        name: String,
        method: String,
    },
}

#[derive(Clone)]
pub struct ViewHistoryGroup {
    pub label: String,
    pub items: Vec<ViewHistoryItem>,
}

#[derive(Clone)]
pub struct ViewHistoryItem {
    pub id: String,
    pub method: String,
    pub url: String,
    pub status_code: Option<String>,
    pub duration: Option<String>,
    pub starred: bool,
}

#[derive(Clone, PartialEq, Eq)]
pub struct ViewEnvironment {
    pub id: String,
    pub name: String,
    pub values: Vec<ViewEnvironmentValue>,
}

#[derive(Clone, PartialEq, Eq)]
pub struct ViewEnvironmentValue {
    pub id: String,
    pub key: String,
    pub value: String,
}

#[derive(Clone, Default, PartialEq)]
pub struct ViewResponse {
    pub retention_notice: Option<&'static str>,
    pub status_code: u16,
    pub status_text: String,
    pub time_ms: u32,
    pub size_kb: f32,
    pub json_lines: Vec<String>,
    pub raw_lines: Vec<String>,
    pub headers: Vec<(String, String)>,
    pub cookies: Vec<(String, String)>,
    pub pre_request_console: Option<String>,
    pub post_request_console: Option<String>,
    pub test_results: Vec<ViewResponseTestResult>,
    pub image: Option<ViewResponseImage>,
}

#[derive(Clone, PartialEq, Eq)]
pub struct ViewResponseTestResult {
    pub name: String,
    pub passed: bool,
    pub message: Option<String>,
}

#[derive(Clone, PartialEq)]
pub struct ViewResponseImage {
    pub bytes: Vec<u8>,
    pub mime_type: String,
}

impl ViewState {
    pub fn from_snapshot(snapshot: &GuiSnapshot) -> Self {
        let mut requests: Vec<ViewRequest> = snapshot
            .sidebar
            .requests
            .iter()
            .map(ViewRequest::from)
            .collect();

        if requests.is_empty() {
            requests.push(ViewRequest::empty());
        }

        let http_requests = snapshot
            .sidebar
            .requests
            .iter()
            .filter(|request| matches!(request.definition.protocol, ProtocolDefinition::Http(_)));
        let request_tabs: Vec<_> = http_requests
            .map(|req| ViewRequestTab {
                id: req.id.clone(),
                title: req.name.clone(),
                is_dirty: req.is_dirty,
                // Saved names are user content, even when they match the draft template.
                default_title: req.name == "Untitled Request"
                    && !snapshot.sidebar.root_requests.iter()
                        .chain(snapshot.sidebar.collections.iter().flat_map(|c| &c.requests))
                        .any(|saved| saved.id == req.id),
            })
            .collect();
        let request_tabs = if request_tabs.is_empty() {
            vec![ViewRequestTab {
                id: DRAFT_REQUEST_ID.to_string(),
                title: "New Request".to_string(),
                is_dirty: false,
                default_title: true,
            }]
        } else {
            request_tabs
        };

        let collections = collection_tree_from_snapshot(
            &snapshot.sidebar.collections,
            &snapshot.sidebar.root_requests,
        );

        Self {
            workspace_name: APP_DISPLAY_NAME.to_string(),
            request_tabs,
            requests,
            collections,
            history_groups: history_groups_from_snapshot(&snapshot.history),
            environments: snapshot
                .environments
                .iter()
                .map(ViewEnvironment::from)
                .collect(),
            selected_environment_id: snapshot.selected_environment_id.clone(),
            response: ViewResponse::from_snapshot(snapshot),
        }
    }

    pub fn request_by_id(&self, id: &str) -> Option<&ViewRequest> {
        self.requests.iter().find(|req| req.id == id)
    }

    pub fn request_method_by_id(&self, id: &str) -> Option<&str> {
        self.request_by_id(id)
            .map(|request| request.method.as_str())
            .or_else(|| {
                self.collections
                    .iter()
                    .find_map(|node| request_method_in_collection(node, id))
            })
    }

    pub fn selected_environment(&self) -> Option<&ViewEnvironment> {
        let selected_id = self.selected_environment_id.as_deref()?;
        self.environments
            .iter()
            .find(|environment| environment.id == selected_id)
    }

    pub fn preferred_http_request_id(&self, current_id: &str) -> Option<&str> {
        self.preferred_request_id(current_id, false)
    }

    pub fn preferred_websocket_request_id(&self, current_id: &str) -> Option<&str> {
        self.preferred_request_id(current_id, true)
    }

    pub fn preferred_shared_editor_request_id(
        &self,
        current_id: &str,
        selected_id: Option<&str>,
    ) -> Option<&str> {
        let uses_shared_editor = |request: &&ViewRequest| {
            request.is_http() || request.is_websocket()
        };
        selected_id
            .and_then(|selected_id| self.request_by_id(selected_id))
            .filter(uses_shared_editor)
            .or_else(|| self.request_by_id(current_id).filter(uses_shared_editor))
            .or_else(|| self.requests.iter().find(uses_shared_editor))
            .map(|request| request.id.as_str())
    }

    fn preferred_request_id(&self, current_id: &str, websocket: bool) -> Option<&str> {
        let matches_protocol = |request: &&ViewRequest| {
            if websocket {
                request.is_websocket()
            } else {
                request.is_http()
            }
        };
        self.request_by_id(current_id)
            .filter(matches_protocol)
            .or_else(|| self.requests.iter().find(matches_protocol))
            .map(|request| request.id.as_str())
    }

}

fn collection_tree_from_snapshot(
    collections: &[SnapshotCollection],
    root_requests: &[SnapshotRequest],
) -> Vec<ViewCollectionNode> {
    let mut children_by_parent: HashMap<&str, Vec<&SnapshotCollection>> = HashMap::new();
    for collection in collections {
        if let Some(parent_id) = collection.parent_id.as_deref() {
            children_by_parent
                .entry(parent_id)
                .or_default()
                .push(collection);
        }
    }
    let mut nodes = collections
        .iter()
        .filter(|collection| collection.parent_id.is_none())
        .map(|collection| collection_node_from_snapshot(collection, &children_by_parent))
        .collect::<Vec<_>>();
    nodes.extend(root_requests.iter().map(request_node_from_snapshot));
    nodes
}

fn collection_node_from_snapshot(
    collection: &SnapshotCollection,
    children_by_parent: &HashMap<&str, Vec<&SnapshotCollection>>,
) -> ViewCollectionNode {
    let mut children = children_by_parent
        .get(collection.id.as_str())
        .into_iter()
        .flatten()
        .map(|child| collection_node_from_snapshot(child, children_by_parent))
        .collect::<Vec<_>>();
    children.extend(collection.requests.iter().map(request_node_from_snapshot));
    ViewCollectionNode::Folder {
        id: collection.id.clone(),
        name: collection.name.clone(),
        children,
    }
}

fn request_node_from_snapshot(request: &SnapshotRequest) -> ViewCollectionNode {
    ViewCollectionNode::Request {
        id: request.id.clone(),
        name: request.name.clone(),
        method: request.method.clone(),
    }
}

fn request_method_in_collection<'a>(node: &'a ViewCollectionNode, id: &str) -> Option<&'a str> {
    match node {
        ViewCollectionNode::Folder { children, .. } => children
            .iter()
            .find_map(|child| request_method_in_collection(child, id)),
        ViewCollectionNode::Request {
            id: request_id,
            method,
            ..
        } => (request_id == id).then_some(method.as_str()),
    }
}

impl From<&SnapshotRequest> for ViewRequest {
    fn from(req: &SnapshotRequest) -> Self {
        Self {
            id: req.id.clone(),
            name: req.name.clone(),
            definition: req.definition.clone(),
            url: req.url.clone(),
            method: req.method.clone(),
            is_dirty: req.is_dirty,
            is_pending: req.is_pending,
            params: req.params.iter().map(ViewKeyValue::from).collect(),
            headers: req.headers.iter().map(ViewKeyValue::from).collect(),
            body: ViewBody::from(&req.body),
            auth: req.auth.clone(),
            pre_request_script: req.pre_request_script.clone().unwrap_or_default(),
            post_request_script: req.post_request_script.clone().unwrap_or_default(),
            settings: req.settings.clone(),
            ws_message_type: req.ws_message_type.clone(),
            ws_message_content: req.ws_message_content.clone(),
            ws_is_connected: req.ws_is_connected,
            ws_messages: req
                .ws_messages
                .iter()
                .map(|message| ViewWsMessage {
                    timestamp: message.timestamp.clone(),
                    sender: message.sender.clone(),
                    content: message.content.clone(),
                    frame_type: message.frame_type.clone(),
                    payload_size: message.payload_size,
                    bytes: message.bytes.clone(),
                })
                .collect(),
        }
    }
}

impl ViewRequest {
    pub fn is_http(&self) -> bool {
        matches!(self.definition.protocol, ProtocolDefinition::Http(_))
    }

    pub fn is_websocket(&self) -> bool {
        matches!(self.definition.protocol, ProtocolDefinition::Websocket(_))
    }

    fn empty() -> Self {
        Self {
            id: DRAFT_REQUEST_ID.to_string(),
            name: String::new(),
            definition: RequestDefinition::empty_http(),
            url: String::new(),
            method: "GET".to_string(),
            is_dirty: false,
            is_pending: false,
            params: Vec::new(),
            headers: Vec::new(),
            body: ViewBody::None,
            auth: AuthorizationItem::None,
            pre_request_script: String::new(),
            post_request_script: String::new(),
            settings: RequestSettingsItem::default(),
            ws_message_type: None,
            ws_message_content: None,
            ws_is_connected: false,
            ws_messages: Vec::new(),
        }
    }
}

impl From<&SnapshotKeyValue> for ViewKeyValue {
    fn from(kv: &SnapshotKeyValue) -> Self {
        Self {
            key: kv.key.clone(),
            value: kv.value.clone(),
            enabled: kv.enabled,
        }
    }
}

impl From<&SnapshotBody> for ViewBody {
    fn from(body: &SnapshotBody) -> Self {
        match body {
            SnapshotBody::None => ViewBody::None,
            SnapshotBody::MultipartParts(parts) => ViewBody::MultipartParts(parts.clone()),
            SnapshotBody::Multipart(items) => {
                ViewBody::Multipart(items.iter().map(ViewKeyValue::from).collect())
            }
            SnapshotBody::Form(items) => {
                ViewBody::Form(items.iter().map(ViewKeyValue::from).collect())
            }
            SnapshotBody::File(val) => ViewBody::File(val.clone()),
            SnapshotBody::Raw(val) => ViewBody::Raw(val.clone()),
            SnapshotBody::Json(val) => ViewBody::Json(val.clone()),
            SnapshotBody::Xml(val) => ViewBody::Xml(val.clone()),
            SnapshotBody::Html(val) => ViewBody::Html(val.clone()),
            SnapshotBody::Javascript(val) => ViewBody::Javascript(val.clone()),
        }
    }
}

impl From<&SnapshotEnvironment> for ViewEnvironment {
    fn from(env: &SnapshotEnvironment) -> Self {
        Self {
            id: env.id.clone(),
            name: env.name.clone(),
            values: env.values.iter().map(ViewEnvironmentValue::from).collect(),
        }
    }
}

impl From<&SnapshotEnvironmentValue> for ViewEnvironmentValue {
    fn from(value: &SnapshotEnvironmentValue) -> Self {
        Self {
            id: value.id.clone(),
            key: value.key.clone(),
            value: value.value.clone(),
        }
    }
}

fn history_groups_from_snapshot(items: &[SnapshotHistoryItem]) -> Vec<ViewHistoryGroup> {
    let mut groups: Vec<ViewHistoryGroup> = Vec::new();
    for item in items {
        let mapped = ViewHistoryItem {
            id: item.id.clone(),
            method: item.method.clone(),
            url: item.url.clone(),
            status_code: item.status_code.clone(),
            duration: item.duration.clone(),
            starred: item.starred,
        };
        if let Some(group) = groups.iter_mut().find(|group| group.label == item.group) {
            group.items.push(mapped);
        } else {
            groups.push(ViewHistoryGroup {
                label: item.group.clone(),
                items: vec![mapped],
            });
        }
    }
    groups
}

impl ViewResponse {
    pub(super) fn retained_bytes(&self) -> usize {
        self.json_lines.iter().chain(&self.raw_lines).map(String::len).sum::<usize>()
            + self.headers.iter().chain(&self.cookies).map(|(key, value)| key.len() + value.len()).sum::<usize>()
            + [&self.pre_request_console, &self.post_request_console].iter().map(|text| text.as_ref().map_or(0, String::len)).sum::<usize>()
            + self.test_results.iter().map(|test| test.name.len() + test.message.as_ref().map_or(0, String::len)).sum::<usize>()
            + self.image.as_ref().map_or(0, |image| image.bytes.len())
    }

    pub(super) fn evict_payload(&mut self, notice: &'static str) {
        *self = Self {
            status_code: self.status_code,
            status_text: std::mem::take(&mut self.status_text),
            time_ms: self.time_ms,
            size_kb: self.size_kb,
            retention_notice: Some(notice),
            ..Default::default()
        };
    }

    pub fn from_snapshot(snapshot: &GuiSnapshot) -> Self {
        let (status_code, status_text) =
            parse_status_line(snapshot.response.status_code.as_deref());
        let time_ms = parse_duration_ms(snapshot.response.duration.as_deref());

        let body = snapshot.response.raw_body.as_ref().unwrap_or(&snapshot.response.body).clone();
        let image = snapshot.response.image.as_ref().map(|image| ViewResponseImage {
            bytes: image.bytes.clone(),
            mime_type: image.mime_type.clone(),
        });
        let body_size = image
            .as_ref()
            .map(|image| image.bytes.len())
            .unwrap_or_else(|| snapshot.response.binary.as_ref().map_or(body.len(), |body| body.received_bytes()));
        let size_kb = (body_size as f32) / 1024.0;
        let raw_lines: Vec<String> = if body.is_empty() {
            Vec::new()
        } else {
            // Keep CRLF and the final newline for lossless retained-text export.
            body.split('\n').map(str::to_string).collect()
        };

        Self {
            status_code,
            status_text,
            retention_notice: snapshot.response.retention_notice,
            time_ms,
            size_kb,
            json_lines: raw_lines.clone(),
            raw_lines,
            headers: snapshot.response.headers.clone(),
            cookies: parse_response_cookies(snapshot.response.cookies.as_deref()),
            pre_request_console: snapshot.response.pre_request_console.clone(),
            post_request_console: snapshot.response.post_request_console.clone(),
            test_results: snapshot
                .response
                .test_results
                .iter()
                .map(|result| ViewResponseTestResult {
                    name: result.name.clone(),
                    passed: result.passed,
                    message: result.message.clone(),
                })
                .collect(),
            image,
        }
    }
}

fn parse_response_cookies(value: Option<&str>) -> Vec<(String, String)> {
    value
        .into_iter()
        .flat_map(str::lines)
        .filter_map(|line| {
            let line = line.trim();
            if line.is_empty() {
                return None;
            }
            let (name, value) = line.split_once(':').unwrap_or((line, ""));
            Some((name.trim().to_string(), value.trim().to_string()))
        })
        .collect()
}

fn parse_status_line(value: Option<&str>) -> (u16, String) {
    let Some(value) = value else {
        return (0, String::new());
    };
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return (0, String::new());
    }

    let mut parts = trimmed.split_whitespace();
    let first = parts.next().unwrap_or("");
    if let Ok(code) = first.parse::<u16>() {
        let text = parts.collect::<Vec<&str>>().join(" ");
        return (code, text);
    }

    (0, trimmed.to_string())
}

fn parse_duration_ms(value: Option<&str>) -> u32 {
    let Some(value) = value else {
        return 0;
    };
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return 0;
    }

    // format!("{:?}", Duration) examples: "123.45ms", "1.2s", "800us", "0ns"
    let mut number = String::new();
    let mut unit = String::new();
    for ch in trimmed.chars() {
        if ch.is_ascii_digit() || ch == '.' {
            number.push(ch);
        } else {
            unit.push(ch);
        }
    }
    let value = number.parse::<f64>().unwrap_or(0.0);
    let ms = match unit.as_str() {
        "ns" => value / 1_000_000.0,
        "us" => value / 1_000.0,
        "ms" => value,
        "s" => value * 1000.0,
        _ => value,
    };
    ms.max(0.0).round() as u32
}
