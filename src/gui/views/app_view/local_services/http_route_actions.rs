use super::*;
use gpui_kit::component::{WindowExt as _, dialog::DialogFooter};
use rustman_application::{
    simulator::HttpRouteConfig,
    simulators::http_routes::{RouteAction, review_route_edit},
};

impl RustmanAppView {
    pub(super) fn http_routes_editable(&self) -> bool {
        !self.workspaces.frozen
            && !self.workspaces.recovery
            && !self.command_admission_blocked
            && !self.shutdown_pending
            && !self.local_services.pending.contains(&SimulatorKind::Http)
            && !self
                .local_services
                .instances
                .contains_key(&SimulatorKind::Http)
    }
    fn route_review_snapshot(
        &self,
        action: RouteAction,
        cx: &Context<Self>,
    ) -> Result<Vec<HttpRouteConfig>, String> {
        let mut routes = self.local_services.http_routes.clone();
        if !matches!(action, RouteAction::Delete) {
            let index = self
                .local_services
                .selected_http_route
                .ok_or("Select an HTTP route")?;
            let slot = routes
                .get_mut(index)
                .ok_or("Selected route is unavailable")?;
            *slot = self.http_route_from_editor(cx)?;
        }
        Ok(routes)
    }
    pub(super) fn review_http_route_action(&mut self, action: RouteAction, cx: &mut Context<Self>) {
        if !self.http_routes_editable() {
            self.set_service_action_error(
                SimulatorKind::Http,
                "Stop HTTP and resolve workspace changes before editing routes".into(),
                cx,
            );
            return;
        }
        let Some(index) = self.local_services.selected_http_route else {
            return;
        };
        let plan = self.route_review_snapshot(action, cx).and_then(|routes| {
            review_route_edit(&routes, index, action).map_err(|e| e.user_message())
        });
        let plan = match plan {
            Ok(plan) => plan,
            Err(error) => {
                self.set_service_action_error(SimulatorKind::Http, error, cx);
                return;
            }
        };
        let plan = std::sync::Arc::new(plan);
        let owner = cx.entity();
        let workspace = self.workspaces.identity();
        let feedback = cx.new(|_| None::<String>);
        self.open_deferred_dialog(cx, move |dialog, window, cx| {
            let layout = ui_layout::DialogLayout::new(window.viewport_size(), px(600.));
            let owner = owner.clone(); let plan = plan.clone(); let workspace = workspace.clone();
            let feedback = feedback.clone();
            let message = feedback.read(cx).clone();
            layout.frame(dialog).title(action.label())
                .child(layout.content().gap_2()
                    .child(Label::new(plan.summary.clone()).whitespace_normal())
                    .child(Label::new(if matches!(action, RouteAction::Delete) { "Unapplied editor changes for this route will also be discarded. The normal session save is scheduled afterward; no service is started." } else { "Applies the current valid route editor to the configuration draft. The normal session save is scheduled afterward; no service is started." }).text_sm().whitespace_normal()))
                .when_some(message, |dialog, message| dialog.child(Label::new(message).text_color(cx.theme().danger).whitespace_normal()))
                .footer(DialogFooter::new()
                    .child(Button::new("http-route-review-cancel").label(tr("Cancel")).on_click(|_,window,cx| window.close_dialog(cx)))
                    .child(Button::new("http-route-review-confirm").primary().label(tr("Apply to configuration"))
                        .on_click(move |_,window,cx| {
                            let applied = owner.update(cx, |this,cx| {
                                if !this.http_routes_editable() || this.workspaces.identity() != workspace || this.local_services.selected_http_route != Some(index) {
                                    feedback.update(cx, |value, cx| { *value = Some("Route workspace or selection changed; close and review again".into()); cx.notify(); });
                                    cx.notify(); return false;
                                }
                                let result = this.route_review_snapshot(action,cx).and_then(|current| plan.apply(&current).map_err(|e|e.user_message()));
                                match result {
                                    Ok((routes,selected)) => {
                                        this.local_services.http_routes=routes;
                                        this.local_services.selected_http_route=selected;
                                        if let Some(index)=selected { this.select_http_route(index,window,cx); }
                                        this.local_services.action_errors.remove(&SimulatorKind::Http);
                                        this.schedule_gui_session_save(cx);
                                        this.set_local_toast_message("HTTP route configuration updated; no service started",cx);
                                        true
                                    }
                                    Err(error) => {
                                        feedback.update(cx, |value, cx| { *value = Some(error); cx.notify(); });
                                        cx.notify(); false
                                    }
                                }
                            });
                            if applied { window.close_dialog(cx); }
                        })))
        });
    }
}
