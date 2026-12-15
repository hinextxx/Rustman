use super::*;
use gpui_kit::component::input::Input;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::Disableable;

impl RustmanAppView {
    pub(super) fn render_network_local_services(&self, cx: &Context<Self>) -> impl IntoElement {
        v_flex()
            .flex_1()
            .w_full()
            .h_full()
            .min_w_0()
            .min_h_0()
            .gap(WORKSPACE_GAP)
            .child(
                div()
                    .w_full()
                    .h(TAB_HEIGHT)
                    .flex_none()
                    .min_w_0()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().tab_bar)
                    .child(
                        self.workspace_tabs(
                            "local-services-network-protocol-tabs",
                            local_service_index(self.local_services.active_network_kind),
                        )
                            .on_click(cx.listener(|this, index: &usize, _, cx| {
                                this.local_services.active_network_kind =
                                    local_service_kind_from_index(*index);
                                this.schedule_gui_session_save(cx);
                                cx.notify();
                            }))
                            .children(
                                LOCAL_SERVICE_KINDS
                                    .into_iter()
                                    .map(|kind| Tab::new().label(kind.label())),
                            ),
                    ),
            )
            .child(div().flex_1().min_w_0().min_h_0().child(
                self.render_local_service_detail(self.local_services.active_network_kind, cx),
            ))
    }

    fn render_local_service_detail(
        &self,
        kind: SimulatorKind,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let instance = self.local_services.instances.get(&kind);
        let pending = self.local_services.pending.contains(&kind);
        let running = instance.is_some_and(|instance| instance.state == SimulatorState::Ready);
        let (status, status_icon) = local_service_status(instance, pending);

        v_flex()
            .flex_1()
            .h_full()
            .w_full()
            .min_w_0()
            .min_h_0()
            .border_1()
            .border_color(cx.theme().border)
            .rounded(cx.theme().radius_lg)
            .overflow_hidden()
            .child(
                // Stretch across the column; percentage width can collapse with wrapped forms.
                h_flex()
                    .flex_shrink_0()
                    .min_w_0()
                    .flex_wrap()
                    .p(PANEL_PADDING)
                    .gap(WORKSPACE_GAP)
                    .items_center()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().secondary.opacity(0.35))
                    .child(
                        h_flex()
                            .flex_1()
                            .min_w(px(220.))
                            .flex_basis(px(220.))
                            .gap_1()
                            .child(
                                h_flex()
                                    .gap_2()
                                    .child(
                                        div()
                                            .text_base()
                                            .font_weight(FontWeight::BOLD)
                                            .child(tr("{protocol} service").replace("{protocol}", kind.label())),
                                    )
                                    .child(
                                        h_flex()
                                            .gap_1()
                                            .text_xs()
                                            .text_color(if running {
                                                cx.theme().success
                                            } else {
                                                cx.theme().muted_foreground
                                            })
                                            .child(Icon::new(status_icon).size(px(13.)))
                                            .child(tr(status)),
                                    ),
                            )
                            .child(Button::new(("service-description", local_service_index(kind))).xsmall().ghost().icon(IconName::Info).tooltip(local_service_description(kind))),
                    )
                    .when(running && kind == SimulatorKind::Http, |this| this.child(
                        Button::new("http-service-inspector").with_size(FORM_CONTROL_SIZE).label(tr("Inspect requests"))
                            .on_click(cx.listener(|this, _, window, cx| this.open_http_service_inspector(window, cx)))))
                    .child(Button::new("network-service-profiles").with_size(FORM_CONTROL_SIZE).label(tr("Profiles")).disabled(running || pending)
                        .tooltip("Save, copy, delete or load independent named service definitions; stop before loading configuration")
                        .on_click(cx.listener(move |this, _, window, cx| this.open_service_profiles(kind, window, cx))))
                    .when(kind == SimulatorKind::Grpc, |this| this.child(
                        Button::new("grpc-service-custom").with_size(FORM_CONTROL_SIZE).label(tr("Custom response")).disabled(running || pending)
                            .on_click(cx.listener(|this, _, window, cx| this.open_grpc_service_editor(window, cx)))))
                    .when(running && rustman_application::simulators::coverage::service_coverage(kind).manual_events, |this| this.child(
                        Button::new("service-event-composer").with_size(FORM_CONTROL_SIZE).label(tr("Send event"))
                            .on_click(cx.listener(move |this, _, window, cx| this.open_service_event_composer(kind, window, cx)))))
                    .when(running, |this| {
                        this.child(
                            Button::new(("service-runtime", local_service_index(kind))).with_size(FORM_CONTROL_SIZE).label(tr("Runtime"))
                                .on_click(cx.listener(move |this, _, window, cx| this.open_service_runtime(kind, window, cx))),
                        ).child(
                            Button::new(("local-service-reset", local_service_index(kind)))
                                .with_size(FORM_CONTROL_SIZE)
                                .ghost()
                                .icon(IconName::Redo2)
                                .label(tr("Reset runtime"))
                                .disabled(rustman_application::simulators::runtime_reset_scope(kind).is_none())
                                .tooltip(rustman_application::simulators::runtime_reset_scope(kind).unwrap_or("No mutable runtime values for this service. Clear observations in Runtime instead."))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.reset_local_service(kind, cx);
                                })),
                        )
                    })
                    .child(
                        form_action((
                            "local-service-detail-toggle",
                            local_service_index(kind) * 2 + usize::from(running),
                        ))
                        .label(if running { tr("Stop") } else { tr("Start") })
                        .loading(pending)
                        .disabled(pending)
                        .when(running, |button| button.danger())
                        .when(!running, |button| button.primary())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.toggle_local_service(kind, cx);
                        })),
                    ),
            )
            .child(
                v_flex()
                    .flex_1()
                    .w_full()
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .p(PANEL_PADDING)
                    .gap(WORKSPACE_GAP)
                    .when_some(self.local_services.action_errors.get(&kind), |this, error| {
                        this.child(Label::new(format!("Last failed action: {error}")).text_sm().text_color(cx.theme().danger).whitespace_normal())
                    })
                    .child(self.render_local_service_profile(kind, running || pending, cx))
                    .when(kind == SimulatorKind::Http, |this| {
                        this.child(self.render_http_tls_configuration(running || pending, cx))
                            .child(self.render_http_route_configuration(running || pending, cx))
                    })
                    .when(kind != SimulatorKind::Http, |this| {
                        this.child(self.render_local_service_configuration(
                            kind,
                            running || pending,
                            cx,
                        ))
                    })
                    .when_some(instance, |this, instance| {
                        let this = this.child(Label::new(format!("Configured binding: {} | Listening: {}. Configuration is locked until Stop; Reset changes scenario state only.",
                            instance.profile.bind, instance.bound_address)).text_xs().whitespace_normal());
                        this.child(self.render_local_service_endpoints(instance, cx))
                    })
                    .when(kind == SimulatorKind::Tcp, |this| {
                        this.child(
                            v_flex()
                                .gap_2()
                                .child(self.render_local_service_section_title(
                                    cx,
                                    "Connected peers",
                                    "Active TCP clients; Stop closes every connection.",
                                ))
                                .when(self.local_services.tcp_peers.is_empty(), |this| {
                                    this.child(div().text_xs().child(tr("No connected clients")))
                                })
                                .children(self.local_services.tcp_peers.iter().enumerate().map(
                                    |(index, peer)| {
                                        gpui_kit::component::list::ListItem::new(("tcp-peer", index))
                                            .child(peer.clone())
                                    },
                                )),
                        )
                    })
                    .child(self.render_local_service_traffic_console(cx)),
            )
    }

    fn render_local_service_profile(
        &self,
        kind: SimulatorKind,
        disabled: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let name = &self.local_services.profile_name_inputs[&kind];
        let bind = &self.local_services.profile_bind_inputs[&kind];
        let scenario = &self.local_services.profile_scenario_inputs[&kind];
        let seed = &self.local_services.profile_seed_inputs[&kind];
        let allow_non_loopback = self.local_services.allow_non_loopback[&kind];

        v_flex()
            .w_full()
            .flex_shrink_0()
            .gap(WORKSPACE_GAP)
            .child(self.render_local_service_section_title(
                cx,
                "Service profile",
                "Listener and deterministic scenario settings.",
            ))
            .child(ui_layout::connection_row()
                .child(labeled_control("Name", px(220.), Input::new(name).with_size(FORM_CONTROL_SIZE).w_full().disabled(disabled)))
                .child(v_flex().flex_1().min_w(px(220.)).gap(LABEL_GAP)
                    .child(Label::new(tr("Bind address")).text_xs())
                    .child(Input::new(bind).with_size(FORM_CONTROL_SIZE).w_full().disabled(disabled)))
                .child(labeled_control("Scenario", px(140.), Input::new(scenario).with_size(FORM_CONTROL_SIZE).w_full().disabled(disabled)))
                .child(labeled_control("Seed", px(88.), Input::new(seed).with_size(FORM_CONTROL_SIZE).w_full().disabled(disabled))))
            .child(Label::new(tr("Port 0 selects a free port. Scenario uses an ASCII slug; seed keeps fixture data deterministic."))
                .text_xs().text_color(cx.theme().muted_foreground).whitespace_normal())
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .p(PANEL_PADDING)
                    .rounded(cx.theme().radius)
                    .bg(cx.theme().danger.opacity(0.08))
                    .child(
                        h_flex()
                            .flex_1().min_w_0().flex_wrap().gap(WORKSPACE_GAP)
                            .child(div().text_sm().child(tr("Allow network exposure")))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(tr("Required before binding to a non-loopback address.")),
                            ),
                    )
                    .child(
                        Switch::new(("local-service-external-bind", local_service_index(kind)))
                            .small()
                            .checked(allow_non_loopback)
                            .disabled(disabled)
                            .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                                this.local_services
                                    .allow_non_loopback
                                    .insert(kind, *checked);
                                this.schedule_gui_session_save(cx);
                                cx.notify();
                            })),
                    ),
            )
    }

    pub(super) fn render_local_service_input(
        &self,
        cx: &Context<Self>,
        label: &str,
        help: &str,
        input: &Entity<InputState>,
        disabled: bool,
    ) -> impl IntoElement {
        v_flex()
            .flex_1()
            .w_full()
            .min_w(px(180.))
            .gap_1()
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr(label).to_string()),
            )
            .child(Input::new(input).w_full().disabled(disabled))
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(help.to_string()),
            )
    }

    pub(super) fn render_local_service_section_title(
        &self,
        cx: &Context<Self>,
        title: &str,
        subtitle: &str,
    ) -> impl IntoElement {
        v_flex()
            .gap_1()
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::BOLD)
                    .child(tr(title).to_string()),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(tr(subtitle).to_string()),
            )
    }

    fn render_local_service_endpoints(
        &self,
        instance: &SimulatorInstance,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        v_flex()
            .w_full()
            .gap_2()
            .child(self.render_local_service_section_title(
                cx,
                "Live endpoints",
                "Copy an address to configure an external client.",
            ))
            .children(
                instance
                    .endpoints
                    .iter()
                    .enumerate()
                    .map(|(index, endpoint)| {
                        let uri = endpoint.uri.clone();
                        let copy_uri = uri.clone();
                        h_flex()
                            .w_full()
                            .gap_2()
                            .p_2()
                            .border_1()
                            .border_color(cx.theme().border)
                            .rounded(cx.theme().radius)
                            .child(
                                div()
                                    .w(px(150.))
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(endpoint.name.clone()),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_sm()
                                    .child(uri.clone()),
                            )
                            .child(Button::new(("local-service-copy-endpoint", index)).xsmall().ghost().icon(IconName::Copy)
                                .tooltip(tr("Copy endpoint URL"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let error = super::super::rest_actions::copy_generated_request_code(copy_uri.clone());
                                    this.set_local_toast_message(super::super::rest::clipboard_action_message("endpoint URL", error.as_deref()), cx);
                                })))

                    }),
            )
    }

    fn render_local_service_traffic_console(&self, cx: &Context<Self>) -> impl IntoElement {
        v_flex()
            .w_full()
            .gap_2()
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .child(self.render_local_service_section_title(
                        cx,
                        "Traffic console",
                        "Retained simulator events. Clear removes this log only; Reset changes scenario cursors. Response preparation is not proof of peer receipt.",
                    ))
                    .child(
                        Button::new("local-service-clear-traffic")
                            .xsmall()
                            .ghost()
                            .icon(IconName::Delete)
                            .label(tr("Clear"))
                            .disabled(self.local_services.logs.is_empty())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.local_services.logs.clear();
                                cx.notify();
                            })),
                    ),
            )
            .child(
                v_flex()
                    .id("local-service-traffic-scroll")
                    .h(px(180.))
                    .min_h_0()
                    .relative()
                    .track_scroll(&self.local_services.log_scroll)
                    .overflow_y_scroll()
                    .vertical_scrollbar(&self.local_services.log_scroll)
                    .border_1()
                    .border_color(cx.theme().border)
                    .rounded(cx.theme().radius)
                    .when(self.local_services.logs.is_empty(), |this| {
                        this.items_center()
                            .justify_center()
                            .gap_2()
                            .text_color(cx.theme().muted_foreground)
                            .child(Icon::new(IconName::SquareTerminal).size(px(24.)))
                            .child(tr("Traffic appears here after a client uses the service."))
                    })
                    .children(
                        self.local_services
                            .logs
                            .iter()
                            .enumerate()
                            .map(|(index, entry)| {
                                h_flex()
                                    .id(("local-service-log", index))
                                    .flex_shrink_0()
                                    .w_full()
                                    .gap_2()
                                    .px_3()
                                    .py_2()
                                    .border_b_1()
                                    .border_color(cx.theme().border)
                                    .text_xs()
                                    .child(
                                        div()
                                            .w(px(64.))
                                            .text_color(cx.theme().muted_foreground)
                                            .child(entry.time.clone()),
                                    )
                                    .child(div().w(px(86.)).child(entry.service.clone()))
                                    .child(
                                        div()
                                            .w(px(112.))
                                            .text_color(cx.theme().muted_foreground)
                                            .child(entry.direction.clone()),
                                    )
                                    .child(div().flex_1().min_w_0().child(entry.summary.clone()))
                            }),
                    ),
            )
    }
}
