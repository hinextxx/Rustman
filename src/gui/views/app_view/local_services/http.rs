use super::*;
use gpui_kit::component::input::Input;
use gpui_kit::component::select::Select;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::Disableable;
use gpui_kit::component::{button::DropdownButton, menu::PopupMenuItem};
use rustman_application::simulators::http_routes::RouteAction;
use rustman_application::simulators::presets::{append_http_preset, HttpPreset};
use rustman_application::simulator::{
    HttpConditions, HttpHeaderConfig, HttpResponseConfig, HttpRouteConfig, HttpRouteMethod, HttpServerConfig,
};

pub(in crate::gui::views::app_view) const HTTP_METHODS: [&str; 8] = [
    "ANY", "GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS",
];

pub(in crate::gui::views::app_view) fn http_route_method_index(method: HttpRouteMethod) -> usize {
    match method {
        HttpRouteMethod::Any => 0,
        HttpRouteMethod::Get => 1,
        HttpRouteMethod::Post => 2,
        HttpRouteMethod::Put => 3,
        HttpRouteMethod::Patch => 4,
        HttpRouteMethod::Delete => 5,
        HttpRouteMethod::Head => 6,
        HttpRouteMethod::Options => 7,
    }
}

pub(super) fn http_route_method_from_value(value: Option<&str>) -> HttpRouteMethod {
    match value {
        Some("GET") => HttpRouteMethod::Get,
        Some("POST") => HttpRouteMethod::Post,
        Some("PUT") => HttpRouteMethod::Put,
        Some("PATCH") => HttpRouteMethod::Patch,
        Some("DELETE") => HttpRouteMethod::Delete,
        Some("HEAD") => HttpRouteMethod::Head,
        Some("OPTIONS") => HttpRouteMethod::Options,
        _ => HttpRouteMethod::Any,
    }
}

pub(in crate::gui::views::app_view) fn format_http_headers(headers: &[HttpHeaderConfig]) -> String {
    headers
        .iter()
        .filter(|header| header.enabled)
        .map(|header| format!("{}: {}", header.name, header.value))
        .collect::<Vec<_>>()
        .join("\n")
}

pub(super) fn parse_http_headers(value: &str) -> Result<Vec<HttpHeaderConfig>, String> {
    value
        .lines()
        .enumerate()
        .filter(|(_, line)| !line.trim().is_empty())
        .map(|(index, line)| {
            let Some((name, value)) = line.split_once(':') else {
                return Err(format!("Header line {} must use Name: Value", index + 1));
            };
            let name = name.trim();
            if name.is_empty() {
                return Err(format!("Header line {} has an empty name", index + 1));
            }
            Ok(HttpHeaderConfig {
                name: name.to_string(),
                value: value.trim().to_string(),
                enabled: true,
            })
        })
        .collect()
}

fn edited_http_headers(value: &str, original: &[HttpHeaderConfig]) -> Result<Vec<HttpHeaderConfig>, String> {
    if value == format_http_headers(original) { return Ok(original.to_vec()); }
    let mut edited = parse_http_headers(value)?;
    edited.extend(original.iter().filter(|row| !row.enabled).cloned());
    Ok(edited)
}

impl RustmanAppView {
    pub(super) fn render_http_tls_configuration(
        &self,
        disabled: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let configured = ["server_certificate", "server_key", "client_ca"].iter()
            .any(|key| !self.local_services.config_inputs[&SimulatorKind::Http][*key].read(cx).value().is_empty());
        let content =         v_flex().w_full().gap(WORKSPACE_GAP)
            .child(self.render_local_service_section_title(cx,"HTTPS / client certificates","Leave all files empty for HTTP. Certificate + key enable HTTPS. A client CA additionally requires mTLS. Stop before editing; HTTPS is loopback-only."))
            .child(h_flex().w_full().items_start().flex_wrap().gap(WORKSPACE_GAP)
                .children([
                    ("server_certificate","Server certificate chain"),
                    ("server_key","Server private key (PKCS#8)"),
                    ("client_ca","Client CA (optional mTLS)"),
                ].into_iter().map(|(key,label)| {
                    let input=self.local_services.config_inputs[&SimulatorKind::Http][key].clone();
                    let picker_input=input.clone();
                    v_flex().flex_grow(1.).flex_basis(px(240.)).min_w(px(240.)).gap_2()
                        .child(gpui_kit::component::label::Label::new(label).id(format!("http-tls-label-{key}")).text_sm())
                        .child(Input::new(&input).w_full().disabled(disabled))
                        .child(Button::new(key).with_size(FORM_CONTROL_SIZE).label(tr("Choose PEM file")).disabled(disabled)
                            .on_click(cx.listener(move |this,_,_,cx|this.prompt_tls_file(picker_input.clone(),cx))))
                })));
        if configured { content.into_any_element() } else {
            self.optional_section("http-tls-details", "HTTPS / client certificates (not configured)", content, cx).into_any_element()
        }

    }

    pub(super) fn render_http_route_configuration(
        &self,
        disabled: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let preset_view = cx.entity();
        v_flex()
            .w_full()
            .gap(WORKSPACE_GAP)
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .gap(WORKSPACE_GAP)
                    .child(
                        div().flex_1().min_w_0().child(self.render_local_service_section_title(
                            cx,
                            "HTTP routes",
                            "For the same path/method, first matching candidate wins. Fallback last. Paths use upstream router specificity; unmatched requests return 404.",
                        )),
                    )
                    .child(div().flex_none().child(
                        DropdownButton::new("http-route-presets").with_size(FORM_CONTROL_SIZE).disabled(disabled)
                        .button(Button::new("http-local-service-add-route")
                            .xsmall()
                            .icon(IconName::Plus)
                            .label(tr("New route"))
                            .disabled(disabled)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.add_http_route(window, cx);
                            })))
                        .dropdown_menu_with_anchor(Anchor::TopRight, workspace_menu(self.focus_handle.clone(), move |mut menu,_,_| {
                            for preset in HttpPreset::ALL {
                                let view = preset_view.clone();
                                menu = menu.item(PopupMenuItem::new(preset.label()).on_click(move |_,window,cx| {
                                    view.update(cx,|this,cx| this.add_http_preset(preset,window,cx));
                                }));
                            }
                            menu
                        })),
                    )),
            )
            .child(
                h_flex()
                    .w_full()
                    .min_h(px(360.))
                    .items_start()
                    .gap(WORKSPACE_GAP)
                    .child(
                        v_flex().w(px(220.)).flex_none().gap_1().children(
                            self.local_services.http_routes.iter().enumerate().map(
                                |(index, route)| {
                                    Button::new(("http-local-service-route", index))
                                        .h(px(52.))
                                        .accessibility_label(format!("Select HTTP route {} {}", index + 1, route.name))
                                        .ghost()
                                        .w_full()
                                        .selected(
                                            self.local_services.selected_http_route == Some(index),
                                        )
                                        .child(
                                            v_flex()
                                                .w_full()
                                                .min_w_0()
                                                .gap_1()
                                                .child(
                                                    h_flex()
                                                        .w_full()
                                                        .gap_2()
                                                        .child(
                                                            div()
                                                                .text_xs()
                                                                .font_weight(FontWeight::BOLD)
                                                                .child(route.method.label()),
                                                        )
                                                        .child(
                                                            div()
                                                                .flex_1()
                                                                .min_w_0()
                                                                .truncate()
                                                                .text_left()
                                                                .child(route.path.clone()),
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .w_full()
                                                        .truncate()
                                                        .text_left()
                                                        .text_xs()
                                                        .text_color(cx.theme().muted_foreground)
                                                        .child(format!("{}. {}{}", index + 1, if route.enabled { "" } else { "[Disabled] " }, route.name)),
                                                ),
                                        )
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            if this.local_services.selected_http_route == Some(index) { return; }
                                            if !disabled && this.local_services.selected_http_route.is_some() && !this.apply_http_route_editor(cx) { return; }
                                            this.select_http_route(index, window, cx);
                                        }))
                                },
                            ),
                        ),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap(WORKSPACE_GAP)
                            .when(self.local_services.selected_http_route.is_some(), |this| {
                                this.child(
                                    ui_layout::connection_row()
                                        .w_full()
                                        .child(
                                            v_flex()
                                                .flex_1()
                                                .min_w(px(104.))
                                                .gap_1()
                                                .child(div().text_xs().child(tr("Route name")))
                                                .child(
                                                    Input::new(
                                                        &self.local_services.http_route_name_input,
                                                    )
                                                    .w_full()
                                                    .disabled(disabled),
                                                ),
                                        )
                                        .child(
                                            v_flex()
                                                .w(px(96.))
                                                .min_w(px(96.))
                                                .gap_1()
                                                .child(div().text_xs().child(tr("Method")))
                                                .child(
                                                    Select::new(
                                                        &self
                                                            .local_services
                                                            .http_route_method_select,
                                                    )
                                                    .w_full()
                                                    .disabled(disabled),
                                                ),
                                        )
                                        .child(
                                            v_flex()
                                                .flex_1()
                                                .min_w(px(120.))
                                                .gap_1()
                                                .child(div().text_xs().child(tr("Path")))
                                                .child(
                                                    Input::new(
                                                        &self.local_services.http_route_path_input,
                                                    )
                                                    .w_full()
                                                    .disabled(disabled),
                                                ),
                                        )
                                        .child(
                                            v_flex()
                                                .w(px(64.))
                                                .min_w(px(64.))
                                                .gap_1()
                                                .child(div().text_xs().child(tr("Status")))
                                                .child(
                                                    Input::new(
                                                            &self
                                                                .local_services
                                                                .http_response_status_input,
                                                    )
                                                    .w_full()
                                                    .disabled(disabled),
                                                ),
                                        )
                                        .child(
                                            v_flex()
                                                .w(px(80.))
                                                .min_w(px(80.))
                                                .gap_1()
                                                .child(div().text_xs().child(tr("Delay (ms)")))
                                                .child(
                                                    Input::new(
                                                            &self
                                                                .local_services
                                                                .http_response_delay_input,
                                                    )
                                                    .w_full()
                                                    .disabled(disabled),
                                                ),
                                        )
                                        .child(
                                            v_flex()
                                                .min_w(px(56.))
                                                .gap_1()
                                                .child(div().text_xs().child(tr("Enabled")))
                                                .child(
                                                    h_flex().h(ui_layout::FORM_CONTROL_HEIGHT).items_center().child(
                                                    Switch::new("http-local-service-route-enabled")
                                                        .small()
                                                        .checked(
                                                            self.local_services.http_route_enabled,
                                                        )
                                                        .disabled(disabled)
                                                        .on_click(cx.listener(
                                                            |this, checked: &bool, _, cx| {
                                                                this.local_services
                                                                    .http_route_enabled = *checked;
                                                                cx.notify();
                                                            },
                                                        ))),
                                                ),
                                        ),
                                )
                                .child(self.optional_section("http-response-sequence", "Response sequence", self.render_http_sequence(disabled,cx), cx))
                                .child(self.optional_section("http-response-conditions", "Exact query / header conditions", v_flex().gap_2()
                                    .child(gpui_kit::component::label::Label::new(tr("All enabled conditions must match. One trimmed Name: Value per line. Query names are case-sensitive; header names are not. Repeated incoming values fail matching. Saved test data only.")).text_xs().whitespace_normal())
                                    .child(div().text_xs().child(tr("Query parameters (decoded)")))
                                    .child(gpui_kit::component::input::Editor::new(&self.local_services.http_conditions_query).h(px(90.)).disabled(disabled))
                                    .child(div().text_xs().child(tr("Request headers")))
                                    .child(gpui_kit::component::input::Editor::new(&self.local_services.http_conditions_headers).h(px(90.)).disabled(disabled)), cx))
                                .child(
                                    v_flex()
                                        .gap_1()
                                        .child(div().text_xs().child(tr("Response headers (enabled rows)")))
                                        .child(
                                            gpui_kit::component::input::Editor::new(
                                                &self.local_services.http_response_headers_input,
                                            )
                                            .h(px(104.))
                                            .disabled(disabled),
                                        ),
                                )
                                .child(
                                    v_flex()
                                        .min_h(px(180.))
                                        .gap_1()
                                        .child(div().text_xs().child(tr("Response body")))
                                        .child(
                                            gpui_kit::component::input::Editor::new(
                                                &self.local_services.http_response_body_input,
                                            )
                                            .h(px(180.))
                                            .disabled(disabled),
                                        ),
                                )
                                .child(
                                    h_flex()
                                        .w_full()
                                        .flex_wrap()
                                        .gap_2()
                                        .justify_between()
                                        .child(
                                            Button::new("http-local-service-delete-route")
                                                .xsmall()
                                                .danger()
                                                .icon(IconName::Delete)
                                                .label(tr("Delete route"))
                                                .disabled(disabled)
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.review_http_route_action(RouteAction::Delete, cx);
                                                })),
                                        )
                                        .child(h_flex().gap_1().flex_wrap()
                                            .child(Button::new("http-route-duplicate").xsmall().label(tr("Duplicate")).disabled(disabled)
                                                .on_click(cx.listener(|this,_,_,cx|this.review_http_route_action(RouteAction::Duplicate,cx))))
                                            .child(Button::new("http-route-up").xsmall().label(tr("Move up")).disabled(disabled || self.local_services.selected_http_route.is_none_or(|i|i==0))
                                                .on_click(cx.listener(|this,_,_,cx|this.review_http_route_action(RouteAction::MoveUp,cx))))
                                            .child(Button::new("http-route-down").xsmall().label(tr("Move down")).disabled(disabled || self.local_services.selected_http_route.is_none_or(|i|i+1>=self.local_services.http_routes.len()))
                                                .on_click(cx.listener(|this,_,_,cx|this.review_http_route_action(RouteAction::MoveDown,cx)))))
                                        .child(
                                            Button::new("http-local-service-apply-route")
                                                .xsmall()
                                                .primary()
                                                .icon(IconName::Check)
                                                .label(tr("Apply changes"))
                                                .disabled(disabled)
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.apply_http_route_editor(cx);
                                                })),
                                        ),
                                )
                            })
                            .when(self.local_services.selected_http_route.is_none(), |this| {
                                this.child(v_flex().h(px(260.)).child(self.render_empty_state(
                                    cx,
                                    "No route selected",
                                    "Create a route to configure an HTTP response.",
                                )))
                            }),
                    ),
            )
    }

    fn add_http_route(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.prepare_http_route_append(cx) { return; }
        let index = self.local_services.http_routes.len();
        let number = (1..=129).find(|n| !self.local_services.http_routes.iter().any(|r| r.path == format!("/api/route-{n}"))).unwrap_or(129);
        let mut routes = self.local_services.http_routes.clone();
        routes.push(HttpRouteConfig {
            name: format!("Route {number}"),
            enabled: true,
            method: HttpRouteMethod::Get,
            path: format!("/api/route-{number}"),
            response: HttpResponseConfig::default(),
        });
        if let Err(error) = (HttpServerConfig { tls: None, routes: routes.clone() }).validate() {
            self.set_service_action_error(SimulatorKind::Http, error.user_message(), cx); return;
        }
        self.local_services.http_routes = routes;
        self.select_http_route(index, window, cx);
        self.schedule_gui_session_save(cx);
    }

    fn prepare_http_route_append(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.http_routes_editable() {
            self.set_local_error_message("Stop HTTP service before editing routes", cx);
            return false;
        }
        self.local_services.selected_http_route.is_none() || self.apply_http_route_editor(cx)
    }

    fn add_http_preset(&mut self, preset: HttpPreset, window: &mut Window, cx: &mut Context<Self>) {
        if !self.prepare_http_route_append(cx) { return; }
        match append_http_preset(&self.local_services.http_routes, preset) {
            Ok(routes) => {
                let index = routes.len() - 1;
                self.local_services.http_routes = routes;
                self.select_http_route(index,window,cx);
                self.schedule_gui_session_save(cx);
                self.set_local_toast_message("Added editable HTTP preset; no service started",cx);
            }
            Err(error) => self.set_local_error_message(error.user_message(),cx),
        }
    }

    pub(super) fn select_http_route(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(route) = self.local_services.http_routes.get(index).cloned() else {
            return;
        };
        self.local_services.selected_http_route = Some(index);
        self.local_services.http_route_enabled = route.enabled;
        self.local_services.http_sequence=super::http_sequence::SequenceEditor::new(Some(&route.response),window,cx);
        self.local_services.http_conditions_query.update(cx,|s,cx|s.set_value(format_http_headers(&route.response.conditions.query),window,cx));
        self.local_services.http_conditions_headers.update(cx,|s,cx|s.set_value(format_http_headers(&route.response.conditions.headers),window,cx));
        self.local_services
            .http_route_name_input
            .update(cx, |state, cx| {
                state.set_value(route.name, window, cx);
            });
        self.local_services
            .http_route_path_input
            .update(cx, |state, cx| {
                state.set_value(route.path, window, cx);
            });
        self.local_services
            .http_response_status_input
            .update(cx, |state, cx| {
                state.set_value(route.response.status.to_string(), window, cx);
            });
        self.local_services
            .http_response_headers_input
            .update(cx, |state, cx| {
                state.set_value(format_http_headers(&route.response.headers), window, cx);
            });
        self.local_services
            .http_response_body_input
            .update(cx, |state, cx| {
                state.set_value(route.response.body, window, cx);
            });
        self.local_services
            .http_response_delay_input
            .update(cx, |state, cx| {
                state.set_value(route.response.delay_ms.to_string(), window, cx);
            });
        self.local_services
            .http_route_method_select
            .update(cx, |state, cx| {
                state.set_selected_index(
                    Some(IndexPath::default().row(http_route_method_index(route.method))),
                    window,
                    cx,
                );
            });
        cx.notify();
    }

    pub(super) fn http_route_from_editor(&self, cx: &Context<Self>) -> Result<HttpRouteConfig, String> {
        let status = self
            .local_services
            .http_response_status_input
            .read(cx)
            .value()
            .trim()
            .parse::<u16>()
            .map_err(|_| "HTTP response status must be a number between 100 and 599".to_string())?;
        let delay_ms = self
            .local_services
            .http_response_delay_input
            .read(cx)
            .value()
            .trim()
            .parse::<u64>()
            .map_err(|_| "HTTP response delay must be a number of milliseconds".to_string())?;
        let (sequence,exhaustion)=self.local_services.http_sequence.current(cx)?;
        let existing = self.local_services.selected_http_route.and_then(|index| self.local_services.http_routes.get(index)).ok_or("Selected route is unavailable")?;
        Ok(HttpRouteConfig {
            name: self
                .local_services
                .http_route_name_input
                .read(cx)
                .value()
                .to_string(),
            enabled: self.local_services.http_route_enabled,
            method: http_route_method_from_value(
                self.local_services
                    .http_route_method_select
                    .read(cx)
                    .selected_value().copied(),
            ),
            path: self
                .local_services
                .http_route_path_input
                .read(cx)
                .value()
                .to_string(),
            response: HttpResponseConfig {
                sequence, exhaustion,
                conditions: HttpConditions {
                    query: edited_http_headers(&self.local_services.http_conditions_query.read(cx).value(), &existing.response.conditions.query)?,
                    headers: edited_http_headers(&self.local_services.http_conditions_headers.read(cx).value(), &existing.response.conditions.headers)?,
                },
                status,
                headers: edited_http_headers(
                    &self
                        .local_services
                        .http_response_headers_input
                        .read(cx)
                        .value(),
                    &existing.response.headers,
                )?,
                body: self
                    .local_services
                    .http_response_body_input
                    .read(cx)
                    .value()
                    .to_string(),
                delay_ms,
            },
        })
    }

    pub(super) fn apply_http_route_editor(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.http_routes_editable() {
            self.set_service_action_error(SimulatorKind::Http, "Stop HTTP and resolve workspace changes before editing routes".into(), cx);
            return false;
        }
        let Some(index) = self.local_services.selected_http_route else {
            self.set_local_error_message("Select an HTTP route first", cx);
            return false;
        };
        let route = match self.http_route_from_editor(cx) {
            Ok(route) => route,
            Err(error) => {
                self.set_service_action_error(SimulatorKind::Http, error, cx);
                return false;
            }
        };
        let mut routes = self.local_services.http_routes.clone();
        if index >= routes.len() {
            self.set_local_error_message("The selected HTTP route no longer exists", cx);
            return false;
        }
        routes[index] = route;
        if let Err(error) = (HttpServerConfig {
            tls: None,
            routes: routes.clone(),
        })
        .validate()
        {
            self.set_service_action_error(SimulatorKind::Http, error.user_message(), cx);
            return false;
        }
        self.local_services.http_routes = routes;
        self.local_services.action_errors.remove(&SimulatorKind::Http);
        self.schedule_gui_session_save(cx);
        self.set_local_toast_message("HTTP route changes applied", cx);
        cx.notify();
        true
    }
}
