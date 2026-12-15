//! Navigation-only catalog search using the Kit list's search and keyboard state.
use super::*;
use gpui_kit::component::{
    WindowExt as _,
    label::Label,
    list::{List, ListDelegate, ListItem, ListState},
};

use rustman_application::catalog_search::{self, Metadata, Query, MAX_ENTRIES, MAX_RESULTS};

#[derive(Clone)]
enum Destination {
    Module(AppModule),
    Realtime(RealtimeMode),
    Industrial(IndustrialMode),
    Request(String),
    Collection(String),
    Service(SimulatorKind),
    IndustrialService(IndustrialMode, String, Option<String>),
    PointList(String),
    Point(String, String),
    MonitorGroup(String),
}

struct Entry {
    title: String,
    context: String,
    search: Metadata,
    destination: Destination,
}

struct SearchFeedback(String);
impl Render for SearchFeedback {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Label::new(self.0.clone()).text_xs().w_full().min_w_0().whitespace_normal()
    }
}

struct CatalogList {
    view: WeakEntity<RustmanAppView>,
    entries: Vec<Entry>,
    results: Vec<usize>,
    selected: Option<IndexPath>,
    feedback: Entity<SearchFeedback>,
    omitted: usize,
    workspace: Option<(rustman_application::domain::WorkspaceId, std::path::PathBuf)>,
}

impl ListDelegate for CatalogList {
    type Item = ListItem;
    fn items_count(&self, _: usize, _: &App) -> usize {
        self.results.len()
    }
    fn perform_search(
        &mut self,
        query: &str,
        _: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) -> Task<()> {
        let feedback = match Query::parse(query) {
            Ok(query) => {
                let matches = self.entries.iter().enumerate().filter(|(_, entry)| query.matches(&entry.search))
                    .map(|(index, _)| index).collect::<Vec<_>>();
                let count = matches.len();
                self.results = matches.into_iter().take(MAX_RESULTS).collect();
                tr("Showing {shown} of {count} matches in {total} indexed entries. {omitted} entries beyond the 10,000-entry limit are not indexed.")
                    .replace("{shown}", &self.results.len().to_string())
                    .replace("{count}", &count.to_string())
                    .replace("{total}", &self.entries.len().to_string())
                    .replace("{omitted}", &self.omitted.to_string())
            }
            Err(error) => { self.results.clear(); error.into() }
        };
        self.selected = None;
        self.feedback.update(cx, |state, cx| { state.0 = feedback; cx.notify(); });
        cx.notify();
        Task::ready(())
    }
    fn set_selected_index(
        &mut self,
        index: Option<IndexPath>,
        _: &mut Window,
        _: &mut Context<ListState<Self>>,
    ) {
        self.selected = index;
    }
    fn render_item(
        &mut self,
        index: IndexPath,
        _: &mut Window,
        cx: &mut Context<ListState<Self>>,
    ) -> Option<ListItem> {
        let entry = self.entries.get(*self.results.get(index.row)?)?;
        let full_path = format!("{} / {}", entry.title, entry.context);
        Some(
            ListItem::new(("quick-open-result", index.row)).accessibility_label(full_path.clone()).child(
                v_flex()
                    .id(("quick-open-path", index.row))
                    .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(full_path.clone()).build(window, cx))
                    .min_w_0()
                    .py_1()
                    .child(div().truncate().child(entry.title.clone()))
                    .child(
                        div()
                            .truncate()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(entry.context.clone()),
                    ),
            ),
        )
    }
    fn confirm(&mut self, _: bool, window: &mut Window, cx: &mut Context<ListState<Self>>) {
        let Some(destination) = self
            .selected
            .and_then(|i| self.results.get(i.row))
            .and_then(|i| self.entries.get(*i))
            .map(|entry| entry.destination.clone())
        else {
            return;
        };
        window.close_dialog(cx);
        let _ = self.view.update(cx, |view, cx| {
            if view.workspaces.identity() != self.workspace || view.workspaces.frozen {
                view.set_local_error_message("Workspace changed; reopen Quick Open", cx);
                return;
            }
            if !view.ensure_point_cells_finished(cx) {
                return;
            }
            match destination {
                Destination::Module(module) => view.set_module(module, cx),
                Destination::Realtime(mode) => {
                    view.set_module(AppModule::Realtime, cx);
                    if view.active_module == AppModule::Realtime {
                        view.set_realtime_mode(mode, cx);
                    }
                }
                Destination::Industrial(mode) => {
                    view.set_module(AppModule::Industrial, cx);
                    if view.active_module == AppModule::Industrial {
                        view.set_industrial_mode(mode, cx);
                    }
                }
                Destination::Request(id) => {
                    if !view.snapshot.sidebar.root_requests.iter().chain(view.snapshot.sidebar.collections.iter().flat_map(|c| &c.requests)).any(|request| request.id == id) {
                        view.set_local_error_message("Request no longer exists; reopen Quick Open", cx); return;
                    }
                    if let Ok(request) = id.parse() { view.reveal_catalog_item(rustman_application::domain::catalog::Member::Request { id: request }, cx); }
                    view.select_request_id(id, cx);
                }
                Destination::Collection(id) => {
                    if !view.snapshot.sidebar.collections.iter().any(|collection| collection.id == id) {
                        view.set_local_error_message("Collection no longer exists; reopen Quick Open", cx); return;
                    }
                    view.set_module(AppModule::Rest, cx);
                    if view.active_module != AppModule::Rest {
                        return;
                    }
                    if let Ok(collection) = id.parse() { view.reveal_catalog_item(rustman_application::domain::catalog::Member::Collection { id: collection }, cx); }
                    view.queue_gui_intent(GuiIntent::SelectCollection { collection_id: id }, cx);
                }
                Destination::Service(kind) => {
                    view.set_module(AppModule::NetworkServices, cx);
                    if view.active_module != AppModule::NetworkServices {
                        return;
                    }
                    view.local_services.active_network_kind = kind;
                    view.schedule_gui_session_save(cx);
                    cx.notify();
                }
                Destination::IndustrialService(mode, id, point) => {
                    if view.active_module == AppModule::Grpc {
                        if let Err(error) = view.grpc.update(cx, |view, cx| view.flush(cx)) {
                            view.set_local_error_message(error, cx); return;
                        }
                    }
                    let Some(index) = view.local_services.industrial_profiles.get(&mode)
                        .and_then(|profiles| profiles.iter().position(|profile| profile.id == id)) else {
                        view.set_local_error_message("Service profile no longer exists", cx); return;
                    };
                    view.set_local_industrial_mode(mode, window, cx);
                    if view.local_services.active_industrial_kind != mode { return; }
                    view.select_industrial_simulator_profile(index, window, cx);
                    if view.local_services.active_industrial_profiles.get(&mode) != Some(&index) { return; }
                    view.set_module(AppModule::IndustrialServices, cx);
                    if view.active_module != AppModule::IndustrialServices { return; }
                    if let Some(point) = point {
                        if !view.local_services.industrial_points.get(&mode).is_some_and(|rows| rows.iter().any(|row| row.id == point)) {
                            view.set_local_error_message("Point no longer exists; reopen Quick Open", cx); return;
                        }
                        view.local_services.industrial_point_search.update(cx, |state, cx| state.set_value("", window, cx));
                        view.local_services.industrial_point_filter.update(cx, |state, cx| state.set_selected_index(Some(IndexPath::default()), window, cx));
                        view.filter_industrial_points(cx);
                        view.local_services.industrial_points_table.update(cx, |table, cx| {
                            if let Some(row) = table.delegate().visible_position(&point) { table.scroll_to_row(row, cx); }
                        });
                    }
                }
                Destination::PointList(id) => view.request_point_navigation(point_lists::PointNavigation::OpenList(id), cx),
                Destination::Point(list, point) => view.request_point_navigation(point_lists::PointNavigation::OpenPoint(list, point), cx),
                Destination::MonitorGroup(name) => view.request_point_navigation(point_lists::PointNavigation::OpenMonitor(name), cx),
            }
        });
    }
    fn cancel(&mut self, window: &mut Window, cx: &mut Context<ListState<Self>>) {
        window.close_dialog(cx);
    }
}

impl RustmanAppView {
    pub(super) fn open_quick_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.ensure_point_cells_finished(cx) {
            return;
        }
        let mut entries = Vec::new();
        let mut omitted = 0usize;
        let mut push = |title: String, path: String, protocol: &str, endpoint: &str, destination| {
            if entries.len() < MAX_ENTRIES {
                let search = Metadata::new(&title, &path, protocol, endpoint);
                let endpoint = catalog_search::endpoint_label(endpoint);
                let context = catalog_search::bounded_label(&if endpoint.is_empty() { path } else { format!("{path} / {endpoint}") });
                entries.push(Entry {
                    title: catalog_search::bounded_label(&title),
                    context,
                    search,
                    destination,
                });
            } else { omitted += 1; }
        };
        // Keep protocol entry points available even in an empty or large catalog.
        for (title, module) in [
            ("REST / HTTP", AppModule::Rest),
            ("GraphQL", AppModule::Graphql),
            ("gRPC", AppModule::Grpc),
        ] {
            push(title.into(), tr("Open client workspace; does not execute").into(), title, "", Destination::Module(module));
        }
        for mode in [RealtimeMode::WebSocket, RealtimeMode::Sse, RealtimeMode::SocketIo,
            RealtimeMode::Mqtt, RealtimeMode::Tcp, RealtimeMode::Udp,
            RealtimeMode::Coap, RealtimeMode::Serial, RealtimeMode::Nats, RealtimeMode::Redis] {
            push(tr(mode.label()).into(), tr("Open realtime client; does not connect").into(), mode.label(), "", Destination::Realtime(mode));
        }
        for mode in IndustrialMode::ALL {
            push(mode.label().into(), tr("Open industrial client; does not connect").into(), mode.label(), "", Destination::Industrial(mode));
        }
        for collection in &self.snapshot.sidebar.collections {
            push(
                collection.name.clone(),
                format!("Collection / {}", catalog_navigation::collection_path(&self.snapshot.sidebar.collections, &collection.id)),
                "collection", "",
                Destination::Collection(collection.id.clone()),
            );
            for request in &collection.requests {
                push(
                    request.name.clone(),
                    format!("{} / {}", request.method, catalog_navigation::collection_path(&self.snapshot.sidebar.collections, &collection.id)),
                    &request_protocol(request), &request.url,
                    Destination::Request(request.id.clone()),
                );
            }
        }
        for request in &self.snapshot.sidebar.root_requests {
            push(
                request.name.clone(),
                format!("{} / Unfiled", request.method),
                &request_protocol(request), &request.url,
                Destination::Request(request.id.clone()),
            );
        }
        for kind in local_services::LOCAL_SERVICE_KINDS {
            let name = self
                .local_services
                .profile_name_inputs
                .get(&kind)
                .map(|input| input.read(cx).value().to_string())
                .unwrap_or_default();
            push(
                name,
                tr("{protocol} service configuration").replace("{protocol}", kind.label()),
                kind.label(), &self.local_services.profile_bind_inputs.get(&kind)
                    .map(|input| input.read(cx).value().to_string()).unwrap_or_default(),
                Destination::Service(kind),
            );
        }
        for mode in IndustrialMode::SERVICES {
            if let Some(profiles) = self.local_services.industrial_profiles.get(&mode) {
                for profile in profiles {
                    push(profile.name.clone(), format!("{} / Industrial service profile", mode.label()), mode.label(), &profile.setting("bind", ""),
                        Destination::IndustrialService(mode, profile.id.clone(), None));
                    let points = if self.local_services.active_industrial_profiles.get(&mode)
                        .and_then(|index| profiles.get(*index)).is_some_and(|active| active.id == profile.id) {
                        self.local_services.industrial_points.get(&mode).map(Vec::as_slice).unwrap_or(&profile.points)
                    } else { &profile.points };
                    for point in points {
                        push(point.name.clone(), format!("{} / Service {} / {} / {}", mode.label(), profile.name, point.target, point.data_type),
                            mode.label(), &profile.setting("bind", ""), Destination::IndustrialService(mode, profile.id.clone(), Some(point.id.clone())));
                    }
                }
            }
        }
        for list in self.industrial.points.read(cx).definitions() {
            let protocol = list.protocol.to_string();
            push(list.name.clone(), format!("{protocol} / Client point list"), &protocol, "", Destination::PointList(list.id.clone()));
            for point in &list.points {
                push(point.name.clone(), format!("{protocol} / {} / {} / {}", list.name, point.target, point.data_type),
                    &protocol, "", Destination::Point(list.id.clone(), point.id.clone()));
            }
        }
        for group in self.industrial.monitor.read(cx).drafts() {
            push(group.config.name.clone(), "OPC UA / Monitoring group".into(), "OPC UA", "", Destination::MonitorGroup(group.config.name));
        }
        let results = (0..entries.len().min(MAX_RESULTS)).collect();
        let feedback = cx.new(|_| SearchFeedback(tr("{total} indexed entries; first 100 matches. {omitted} entries beyond the 10,000-entry limit are not indexed.")
            .replace("{total}", &entries.len().to_string())
            .replace("{omitted}", &omitted.to_string())));
        let delegate = CatalogList {
            view: cx.entity().downgrade(),
            entries,
            results,
            selected: None,
            feedback: feedback.clone(),
            omitted,
            workspace: self.workspaces.identity(),
        };
        let list = cx.new(|cx| {
            let mut state = ListState::new(delegate, window, cx).searchable(true);
            state.set_selected_index(Some(IndexPath::default()), window, cx);
            state
        });
        let focus = list.focus_handle(cx);
        self.open_deferred_dialog_with_focus(Some(focus), cx, move |dialog, window, _| {
            let layout = ui_layout::DialogLayout::new(window.viewport_size(), px(680.));
            layout.frame(dialog).title(tr("Quick Open"))
                .child(tr("Current names, paths and endpoint metadata only; no bodies, credential fields, URL userinfo/query/fragment or automatic execution. Metadata itself may be private. Reopen to refresh changed definitions."))
                .child(tr("Combine words with protocol:, path: or endpoint: filters. Example: protocol:GET endpoint:localhost"))
                .child(feedback.clone())
                .child(layout.pane(px(360.)).child(List::new(&list).search_placeholder(tr("Name, path, protocol or endpoint...")).h_full()))
        });
    }
}

fn request_protocol(request: &crate::gui::snapshot::RequestItem) -> String {
    use rustman_application::domain::request::{ProtocolDefinition, IndustrialInput, industrial::ModbusTransport};
    match &request.definition.protocol {
        ProtocolDefinition::Http(_) => format!("HTTP REST {}", request.method),
        ProtocolDefinition::Industrial(input) => match input {
            IndustrialInput::Modbus(input) => match input.transport {
                ModbusTransport::Tcp => "Modbus TCP".into(), ModbusTransport::Rtu => "Modbus RTU".into(),
            },
            IndustrialInput::OpcUa(_) => "OPC UA".into(),
            IndustrialInput::Plc(input) => format!("{:?}", input.protocol),
        },
        _ => request.method.clone(),
    }
}
