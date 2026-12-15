use crate::gui::i18n::LocalizedOption;
use super::LocalServicesState;
use crate::gui::views::app_view::RustmanAppView;
use gpui_kit::{Context, Subscription, Window};
use gpui_kit::component::select::SearchableVec;

impl LocalServicesState {
    pub(super) fn bind_configuration(
        &self,
        _window: &mut Window,
        cx: &mut Context<RustmanAppView>,
    ) -> Vec<Subscription> {
        let mut subscriptions = vec![
            cx.subscribe(&self.industrial_point_type_input, |_, _, _: &gpui_kit::component::input::InputEvent, cx| cx.notify()),
            cx.subscribe(&self.industrial_point_access_select, |_, _, _: &gpui_kit::component::select::SelectEvent<SearchableVec<&'static str>>, cx| cx.notify()),
            cx.subscribe(&self.industrial_point_search, |view, _, _: &gpui_kit::component::input::InputEvent, cx| view.filter_industrial_points(cx)),
            cx.subscribe(&self.industrial_point_filter, |view, _, _: &gpui_kit::component::select::SelectEvent<SearchableVec<LocalizedOption>>, cx| view.filter_industrial_points(cx)),
            cx.subscribe_in(
                &self.industrial_profile_select,
                _window,
                |view,
                 select,
                 _: &gpui_kit::component::select::SelectEvent<SearchableVec<String>>,
                 window,
                 cx| {
                    let Some(name) = select.read(cx).selected_value() else {
                        return;
                    };
                    let mode = view.local_services.active_industrial_kind;
                    let index = view.local_services.industrial_profiles[&mode].iter()
                        .position(|profile| profile.name == *name);
                    if let Some(index) = index {
                        view.select_industrial_simulator_profile(index, window, cx);
                    }
                },
            ),
            cx.subscribe(
                &self.industrial_profile_name_input,
                |view, _, _: &gpui_kit::component::input::InputEvent, cx| {
                    view.schedule_gui_session_save(cx);
                },
            ),
            cx.subscribe_in(
                &self.industrial_points_table,
                _window,
                |view, table, event: &gpui_kit::component::table::TableEvent, window, cx| {
                    if let gpui_kit::component::table::TableEvent::SelectRow(index) = event {
                        if view.service_inspector_dirty(cx) {
                            // SelectRow fires after GPUI Kit has moved the highlight.
                            table.update(cx, |table, cx| table.clear_selection(cx));
                            view.set_local_error_message("Apply or discard Advanced edits before selecting another point", cx);
                            return;
                        }
                        let id = table.read(cx).delegate().visible_id(*index).map(str::to_string);
                        let mode = view.local_services.active_industrial_kind;
                        if let Some(index) = id.and_then(|id| view.local_services.industrial_points[&mode].iter().position(|point| point.id == id)) {
                            view.select_industrial_simulator_point(index, window, cx);
                        }
                    }
                },
            ),
        ];

        let local_service_profile_inputs = self
            .profile_name_inputs
            .values()
            .chain(self.profile_bind_inputs.values())
            .chain(self.profile_scenario_inputs.values())
            .chain(self.profile_seed_inputs.values())
            .chain(
                self.config_inputs
                    .values()
                    .flat_map(|fields| fields.values()),
            )
            .cloned()
            .collect::<Vec<_>>();
        for input in local_service_profile_inputs {
            subscriptions.push(cx.subscribe(
                &input,
                |view, _, _: &gpui_kit::component::input::InputEvent, cx| {
                    view.schedule_gui_session_save(cx);
                },
            ));
        }

        subscriptions
    }
}
