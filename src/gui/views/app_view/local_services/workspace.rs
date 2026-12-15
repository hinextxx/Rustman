use crate::gui::i18n::{LocalizedOption, LocalizedPlaceholder as _};
use gpui_kit::component::input::EditorState;
mod bindings;

use crate::gui::session::{
    IndustrialSimulatorPointDraft, IndustrialSimulatorProfileDraft, LocalServiceProfileDraft,
    LocalServicesDraft,
};
use crate::gui::views::app_view::{
    active_industrial_profile, industrial, local_services,
    state::{IndustrialMode, LocalServiceLogEntry},
    RustmanAppView,
};
use gpui_kit::{AppContext, Context, Entity, ScrollHandle, Subscription, Window};
use gpui_kit::component::{
    input::InputState,
    select::{SearchableVec, SelectState},
    table::TableState,
    IndexPath,
};
use rustman_application::{
    simulator::{HttpRouteConfig, SimulatorInstance, SimulatorKind},
    simulators::LocalSimulators,
};
use std::collections::{HashMap, HashSet, VecDeque};

pub(in crate::gui::views::app_view) struct LocalServicesState {
    pub(in crate::gui::views::app_view) simulation: industrial::simulation::SimulationEditor,
    _subscriptions: Vec<Subscription>,
    pub(in crate::gui::views::app_view) tcp_peers: Vec<String>,
    pub(in crate::gui::views::app_view) controller: LocalSimulators,
    pub(in crate::gui::views::app_view) instances: HashMap<SimulatorKind, SimulatorInstance>,
    pub(in crate::gui::views::app_view) last_instance_ids: HashMap<SimulatorKind, String>,
    pub(in crate::gui::views::app_view) action_errors: HashMap<SimulatorKind, String>,
    pub(in crate::gui::views::app_view) pending: HashSet<SimulatorKind>,
    pub(in crate::gui::views::app_view) active_network_kind: SimulatorKind,
    pub(in crate::gui::views::app_view) active_industrial_kind: IndustrialMode,
    pub(in crate::gui::views::app_view) industrial_profiles:
        HashMap<IndustrialMode, Vec<IndustrialSimulatorProfileDraft>>,
    pub(in crate::gui::views::app_view) active_industrial_profiles: HashMap<IndustrialMode, usize>,
    pub(in crate::gui::views::app_view) industrial_profile_select:
        Entity<SelectState<SearchableVec<String>>>,
    pub(in crate::gui::views::app_view) industrial_profile_name_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) industrial_points:
        HashMap<IndustrialMode, Vec<IndustrialSimulatorPointDraft>>,
    pub(in crate::gui::views::app_view) industrial_points_table:
        Entity<TableState<industrial::table::IndustrialSimulatorPointTableDelegate>>,
    pub(in crate::gui::views::app_view) selected_industrial_point: Option<usize>,
    pub(in crate::gui::views::app_view) industrial_point_search: Entity<InputState>,
    pub(in crate::gui::views::app_view) industrial_point_filter: Entity<SelectState<SearchableVec<LocalizedOption>>>,
    pub(in crate::gui::views::app_view) selected_industrial_points: HashSet<String>,
    pub(in crate::gui::views::app_view) industrial_point_device_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) industrial_point_name_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) industrial_point_target_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) industrial_point_type_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) industrial_point_value_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) industrial_point_access_select:
        Entity<SelectState<SearchableVec<&'static str>>>,
    pub(in crate::gui::views::app_view) industrial_point_enabled: bool,
    pub(in crate::gui::views::app_view) config_inputs:
        HashMap<SimulatorKind, HashMap<String, Entity<InputState>>>,
    pub(in crate::gui::views::app_view) profile_name_inputs:
        HashMap<SimulatorKind, Entity<InputState>>,
    pub(in crate::gui::views::app_view) profile_bind_inputs:
        HashMap<SimulatorKind, Entity<InputState>>,
    pub(in crate::gui::views::app_view) profile_scenario_inputs:
        HashMap<SimulatorKind, Entity<InputState>>,
    pub(in crate::gui::views::app_view) profile_seed_inputs:
        HashMap<SimulatorKind, Entity<InputState>>,
    pub(in crate::gui::views::app_view) allow_non_loopback: HashMap<SimulatorKind, bool>,
    pub(in crate::gui::views::app_view) http_routes: Vec<HttpRouteConfig>,
    pub(in crate::gui::views::app_view) selected_http_route: Option<usize>,
    pub(in crate::gui::views::app_view) http_route_name_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) http_route_method_select:
        Entity<SelectState<SearchableVec<&'static str>>>,
    pub(in crate::gui::views::app_view) http_route_path_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) http_response_status_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) http_response_headers_input: Entity<EditorState>,
    pub(in crate::gui::views::app_view) http_response_body_input: Entity<EditorState>,
    pub(in crate::gui::views::app_view) http_response_delay_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) http_route_enabled: bool,
    pub(in crate::gui::views::app_view) http_sequence: super::http_sequence::SequenceEditor,
    pub(in crate::gui::views::app_view) http_conditions_query: Entity<EditorState>,
    pub(in crate::gui::views::app_view) http_conditions_headers: Entity<EditorState>,
    pub(in crate::gui::views::app_view) logs: VecDeque<LocalServiceLogEntry>,
    pub(in crate::gui::views::app_view) log_scroll: ScrollHandle,
    pub(in crate::gui::views::app_view) log_auto_scroll: bool,
}

impl LocalServicesState {
    pub(in crate::gui::views::app_view) fn new(
        local_service_controller: LocalSimulators,
        local_services_draft: LocalServicesDraft,
        industrial_profiles: HashMap<IndustrialMode, Vec<IndustrialSimulatorProfileDraft>>,
        active_industrial_profiles: HashMap<IndustrialMode, usize>,
        _window: &mut Window,
        cx: &mut Context<RustmanAppView>,
    ) -> Self {
        let active_local_industrial_mode =
            IndustrialMode::from_index(local_services_draft.active_industrial_kind);
        let active_local_industrial_mode = if IndustrialMode::SERVICES.contains(&active_local_industrial_mode) { active_local_industrial_mode } else { IndustrialMode::Modbus };
        let industrial_points = IndustrialMode::SERVICES
            .into_iter()
            .map(|mode| {
                let rows = active_industrial_profile(
                    &industrial_profiles,
                    &active_industrial_profiles,
                    mode,
                )
                .points
                .clone();
                (mode, rows)
            })
            .collect::<std::collections::HashMap<_, _>>();
        let initial_profile_index = active_industrial_profiles
            .get(&active_local_industrial_mode)
            .copied()
            .unwrap_or(0);
        let initial_profiles = industrial_profiles
            .get(&active_local_industrial_mode)
            .expect("every industrial protocol has profiles");
        let industrial_profile_select = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(
                    initial_profiles
                        .iter()
                        .map(|profile| profile.name.clone())
                        .collect::<Vec<_>>(),
                ),
                Some(IndexPath::default().row(initial_profile_index)),
                _window,
                cx,
            )
            .searchable(true)
        });
        let industrial_profile_name_input = cx.new(|cx| {
            InputState::new(_window, cx)
                .default_value(initial_profiles[initial_profile_index].name.clone())
                .localized_placeholder("Profile name", _window, cx)
        });
        let initial_industrial_points = industrial_points
            .get(&active_local_industrial_mode)
            .cloned()
            .unwrap_or_default();
        let initial_industrial_point = initial_industrial_points.first().cloned();
        let point_table_owner = cx.entity().downgrade();
        let industrial_points_table = cx.new(|cx| {
            let mut table = TableState::new(
                industrial::table::IndustrialSimulatorPointTableDelegate::new(
                    initial_industrial_points,
                    active_local_industrial_mode.supports_simulation(),
                ).with_owner(point_table_owner),
                _window,
                cx,
            );
            if initial_industrial_point.is_some() {
                table.set_selected_row(0, cx);
            }
            table
        });
        let industrial_point_device_input = cx.new(|cx| {
            InputState::new(_window, cx)
                .default_value(
                    initial_industrial_point
                        .as_ref()
                        .map(|point| point.device_id.clone())
                        .unwrap_or_default(),
                )
                .localized_placeholder("Device or unit", _window, cx)
        });
        let industrial_point_name_input = cx.new(|cx| {
            InputState::new(_window, cx)
                .default_value(
                    initial_industrial_point
                        .as_ref()
                        .map(|point| point.name.clone())
                        .unwrap_or_default(),
                )
                .localized_placeholder("Point name", _window, cx)
        });
        let industrial_point_target_input = cx.new(|cx| {
            InputState::new(_window, cx)
                .default_value(
                    initial_industrial_point
                        .as_ref()
                        .map(|point| point.target.clone())
                        .unwrap_or_default(),
                )
                .localized_placeholder("Protocol address or target", _window, cx)
        });
        let industrial_point_type_input = cx.new(|cx| {
            InputState::new(_window, cx)
                .default_value(
                    initial_industrial_point
                        .as_ref()
                        .map(|point| point.data_type.clone())
                        .unwrap_or_default(),
                )
                .localized_placeholder("Data type", _window, cx)
        });
        let industrial_point_value_input = cx.new(|cx| {
            InputState::new(_window, cx)
                .default_value(
                    initial_industrial_point
                        .as_ref()
                        .map(|point| point.value.clone())
                        .unwrap_or_default(),
                )
                .localized_placeholder("Initial value", _window, cx)
        });
        let industrial_point_access_select = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(vec!["Read / Write", "Read only"]),
                Some(
                    IndexPath::default().row(usize::from(
                        initial_industrial_point
                            .as_ref()
                            .is_some_and(|point| !point.writable),
                    )),
                ),
                _window,
                cx,
            )
        });
        let mut local_service_config_inputs = std::collections::HashMap::new();
        let mut local_service_profile_name_inputs = std::collections::HashMap::new();
        let mut local_service_profile_bind_inputs = std::collections::HashMap::new();
        let mut local_service_profile_scenario_inputs = std::collections::HashMap::new();
        let mut local_service_profile_seed_inputs = std::collections::HashMap::new();
        let mut local_service_allow_non_loopback = std::collections::HashMap::new();
        for kind in local_services::LOCAL_SERVICE_KINDS {
            let profile = local_services_draft
                .profiles
                .get(&kind)
                .cloned()
                .unwrap_or_else(|| LocalServiceProfileDraft::for_kind(kind));
            let mut config_fields = local_services::configuration::default_fields(kind);
            for (key, value) in profile.config_fields {
                if config_fields.contains_key(&key) {
                    config_fields.insert(key, value);
                }
            }
            local_service_config_inputs.insert(
                kind,
                config_fields
                    .into_iter()
                    .map(|(key, value)| {
                        (
                            key,
                            cx.new(|cx| InputState::new(_window, cx).default_value(value)),
                        )
                    })
                    .collect(),
            );
            local_service_profile_name_inputs.insert(
                kind,
                cx.new(|cx| {
                    InputState::new(_window, cx)
                        .default_value(profile.name)
                        .localized_placeholder("Service name", _window, cx)
                }),
            );
            local_service_profile_bind_inputs.insert(
                kind,
                cx.new(|cx| {
                    InputState::new(_window, cx)
                        .default_value(profile.bind)
                        .placeholder("127.0.0.1:0")
                }),
            );
            local_service_profile_scenario_inputs.insert(
                kind,
                cx.new(|cx| {
                    InputState::new(_window, cx)
                        .default_value(profile.scenario)
                        .placeholder("basic")
                }),
            );
            local_service_profile_seed_inputs.insert(
                kind,
                cx.new(|cx| {
                    InputState::new(_window, cx)
                        .default_value(profile.seed)
                        .placeholder("0")
                }),
            );
            local_service_allow_non_loopback.insert(kind, profile.allow_non_loopback);
        }
        let local_service_http_routes = local_services_draft.http_routes;
        let selected_http_route = (!local_service_http_routes.is_empty()).then_some(0);
        let initial_http_route = local_service_http_routes.first();
        let initial_http_route_enabled = initial_http_route
            .map(|route| route.enabled)
            .unwrap_or(true);
        let http_route_name_input = cx.new(|cx| {
            InputState::new(_window, cx)
                .default_value(
                    initial_http_route
                        .map(|route| route.name.clone())
                        .unwrap_or_default(),
                )
                .localized_placeholder("Route name", _window, cx)
        });
        let http_route_method_select = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(local_services::HTTP_METHODS.to_vec()),
                Some(
                    IndexPath::default().row(local_services::http_route_method_index(
                        initial_http_route
                            .map(|route| route.method)
                            .unwrap_or_default(),
                    )),
                ),
                _window,
                cx,
            )
        });
        let http_route_path_input = cx.new(|cx| {
            InputState::new(_window, cx)
                .default_value(
                    initial_http_route
                        .map(|route| route.path.clone())
                        .unwrap_or_default(),
                )
                .placeholder("/api/resource")
        });
        let http_response_status_input = cx.new(|cx| {
            InputState::new(_window, cx)
                .default_value(
                    initial_http_route
                        .map(|route| route.response.status.to_string())
                        .unwrap_or_else(|| "200".to_string()),
                )
                .placeholder("200")
        });
        let http_response_headers_input = cx.new(|cx| {
            EditorState::new(_window, cx).language("http")
                .default_value(
                    initial_http_route
                        .map(|route| local_services::format_http_headers(&route.response.headers))
                        .unwrap_or_default(),
                )
                .placeholder("Content-Type: application/json")
        });
        let http_response_body_input = cx.new(|cx| {
            EditorState::new(_window, cx).language("json")
                .default_value(
                    initial_http_route
                        .map(|route| route.response.body.clone())
                        .unwrap_or_default(),
                )
                .localized_placeholder("Response body", _window, cx)
        });
        let http_response_delay_input = cx.new(|cx| {
            InputState::new(_window, cx)
                .default_value(
                    initial_http_route
                        .map(|route| route.response.delay_ms.to_string())
                        .unwrap_or_else(|| "0".to_string()),
                )
                .placeholder("0")
        });
        let http_conditions_query = cx.new(|cx| EditorState::new(_window,cx).default_value(initial_http_route.map(|r|local_services::format_http_headers(&r.response.conditions.query)).unwrap_or_default()));
        let http_conditions_headers = cx.new(|cx| EditorState::new(_window,cx).default_value(initial_http_route.map(|r|local_services::format_http_headers(&r.response.conditions.headers)).unwrap_or_default()));
        let http_sequence=super::http_sequence::SequenceEditor::new(initial_http_route.map(|r|&r.response),_window,cx);
        let mut state = Self {
            simulation: industrial::simulation::SimulationEditor::new(initial_industrial_point.as_ref().map(|p| &p.simulation), _window, cx),
            _subscriptions: Vec::new(),
            tcp_peers: Vec::new(),
            controller: local_service_controller,
            instances: Default::default(),
            last_instance_ids: Default::default(),
            action_errors: Default::default(),
            pending: Default::default(),
            active_network_kind: local_services::local_service_kind_from_index(
                local_services_draft.active_network_kind,
            ),
            active_industrial_kind: IndustrialMode::from_index(local_services_draft.active_industrial_kind),
            industrial_profiles,
            active_industrial_profiles,
            industrial_profile_select,
            industrial_profile_name_input,
            industrial_points,
            industrial_points_table,
            selected_industrial_point: initial_industrial_point.as_ref().map(|_| 0),
            selected_industrial_points: HashSet::new(),
            industrial_point_search: cx.new(|cx| InputState::new(_window, cx).localized_placeholder("Search name, device, target or type", _window, cx)),
            industrial_point_filter: cx.new(|cx| SelectState::new(SearchableVec::new(["All states", "Enabled", "Disabled"].map(LocalizedOption).to_vec()), Some(IndexPath::default().row(0)), _window, cx)),
            industrial_point_device_input,
            industrial_point_name_input,
            industrial_point_target_input,
            industrial_point_type_input,
            industrial_point_value_input,
            industrial_point_access_select,
            industrial_point_enabled: initial_industrial_point
                .as_ref()
                .is_none_or(|point| point.enabled),
            config_inputs: local_service_config_inputs,
            profile_name_inputs: local_service_profile_name_inputs,
            profile_bind_inputs: local_service_profile_bind_inputs,
            profile_scenario_inputs: local_service_profile_scenario_inputs,
            profile_seed_inputs: local_service_profile_seed_inputs,
            allow_non_loopback: local_service_allow_non_loopback,
            http_routes: local_service_http_routes,
            selected_http_route,
            http_route_name_input,
            http_route_method_select,
            http_route_path_input,
            http_response_status_input,
            http_response_headers_input,
            http_response_body_input,
            http_response_delay_input,
            http_route_enabled: initial_http_route_enabled,
            http_conditions_query, http_conditions_headers, http_sequence,
            logs: VecDeque::new(),
            log_scroll: ScrollHandle::new(),
            log_auto_scroll: true,
        };
        state._subscriptions = state.bind_configuration(_window, cx);
        state
    }
}
