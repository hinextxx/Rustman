use gpui_kit::component::label::Label;
pub(super) mod workspace;

use std::collections::{HashMap, HashSet};

use super::*;
use rustman_application::simulator::{
    HttpServerConfig, SimulatorConfig, SimulatorEndpoint, SimulatorInstance, SimulatorState,
    TrafficDirection,
};

pub(super) mod configuration;
mod http;
mod http_route_actions;
mod http_inspector;
mod http_sequence;
mod industrial;
mod network;
pub(super) mod live_events;
pub(super) mod profiles;
mod grpc_custom;
mod runtime;
mod ownership;

pub(super) use http::{format_http_headers, http_route_method_index, HTTP_METHODS};

pub(super) const LOCAL_SERVICE_KINDS: [SimulatorKind; 11] = [
    SimulatorKind::Http,
    SimulatorKind::WebSocket,
    SimulatorKind::Graphql,
    SimulatorKind::Sse,
    SimulatorKind::SocketIo,
    SimulatorKind::Mqtt,
    SimulatorKind::Tcp,
    SimulatorKind::Udp,
    SimulatorKind::OAuth,
    SimulatorKind::Grpc,
    SimulatorKind::Coap,
];

pub(super) fn local_service_kind_from_index(index: usize) -> SimulatorKind {
    LOCAL_SERVICE_KINDS
        .get(index)
        .copied()
        .unwrap_or(SimulatorKind::Http)
}

pub(super) fn local_service_index(kind: SimulatorKind) -> usize {
    LOCAL_SERVICE_KINDS
        .iter()
        .position(|candidate| *candidate == kind)
        .expect("all supported local services have a stable index")
}

fn local_service_description(kind: SimulatorKind) -> String {
    rustman_application::simulators::coverage::service_coverage(kind).description()
}

fn preferred_endpoint_name(kind: SimulatorKind) -> &'static str {
    match kind {
        SimulatorKind::Coap => "/hello",
        SimulatorKind::Grpc => "gRPC endpoint",
        SimulatorKind::OAuth => "Protected resource",
        SimulatorKind::Http | SimulatorKind::WebSocket => "Echo",
        SimulatorKind::Graphql => "GraphQL endpoint",
        SimulatorKind::Sse => "Event stream",
        SimulatorKind::SocketIo => "Socket.IO endpoint",
        SimulatorKind::Mqtt => "MQTT broker",
        SimulatorKind::Tcp | SimulatorKind::Udp => "Socket endpoint",
    }
}

fn preferred_endpoint(instance: &SimulatorInstance) -> Option<&SimulatorEndpoint> {
    let preferred_name = preferred_endpoint_name(instance.profile.kind);
    instance
        .endpoints
        .iter()
        .find(|endpoint| endpoint.name == preferred_name)
        .or_else(|| instance.endpoints.first())
}

fn local_service_status(
    instance: Option<&SimulatorInstance>,
    pending: bool,
) -> (&'static str, IconName) {
    if pending {
        return ("Working", IconName::LoaderCircle);
    }
    match instance.map(|instance| instance.state) {
        Some(SimulatorState::Ready) => ("Running", IconName::CircleCheck),
        Some(SimulatorState::Failed) => ("Failed", IconName::CircleX),
        Some(SimulatorState::Starting | SimulatorState::Stopping) => {
            ("Working", IconName::LoaderCircle)
        }
        Some(SimulatorState::Stopped) | None => ("Stopped", IconName::Globe),
    }
}

fn apply_local_service_state_change(
    instances: &mut HashMap<SimulatorKind, SimulatorInstance>,
    pending: &mut HashSet<SimulatorKind>,
    instance: SimulatorInstance,
) {
    let kind = instance.profile.kind;
    match instance.state {
        SimulatorState::Starting | SimulatorState::Stopping => {
            pending.insert(kind);
        }
        SimulatorState::Ready => {
            pending.remove(&kind);
            instances.insert(kind, instance);
        }
        SimulatorState::Stopped | SimulatorState::Failed => {
            pending.remove(&kind);
            instances.remove(&kind);
        }
    }
}

impl RustmanAppView {
    pub(super) fn render_network_services_module(
        &self,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        self.render_services_module(
            self.render_network_local_services(cx).into_any_element(),
            cx,
        )
    }

    pub(super) fn render_industrial_services_module(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        self.render_services_module(
            self.render_industrial_local_services(window, cx).into_any_element(),
            cx,
        )
    }

    fn render_services_module(
        &self,
        body: AnyElement,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        v_flex()
            .flex_1()
            .h_full()
            .min_w_0()
            .min_h_0()
            .bg(cx.theme().background)
            .child(self.render_app_header(cx))
            .child(
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .p(PANEL_PADDING)
                    .gap(WORKSPACE_GAP)
                    .child(body),
            )
    }
}

impl RustmanAppView {
    fn set_service_action_error(&mut self, kind: SimulatorKind, message: String, cx: &mut Context<Self>) {
        self.local_services.action_errors.insert(kind, message.chars().take(2048).collect());
        self.set_local_error_message(message, cx);
    }
    pub(super) fn local_service_profile(
        &self,
        kind: SimulatorKind,
        cx: &App,
    ) -> Result<SimulatorProfile, String> {
        let input_value = |inputs: &HashMap<SimulatorKind, Entity<InputState>>| {
            inputs[&kind].read(cx).value().trim().to_string()
        };
        let bind = input_value(&self.local_services.profile_bind_inputs)
            .parse()
            .map_err(|_| "Bind address must use host:port, for example 127.0.0.1:0".to_string())?;
        let seed = input_value(&self.local_services.profile_seed_inputs)
            .parse::<u64>()
            .map_err(|_| "Seed must be a positive whole number or zero".to_string())?;
        let profile = SimulatorProfile {
            name: input_value(&self.local_services.profile_name_inputs),
            kind,
            bind,
            scenario: input_value(&self.local_services.profile_scenario_inputs),
            seed,
            allow_non_loopback: self.local_services.allow_non_loopback[&kind],
            config: if kind == SimulatorKind::Http {
                let SimulatorConfig::Http(mut config) = configuration::config_from_fields(
                    kind,
                    &self.local_service_config_fields(kind, cx),
                )?
                else {
                    unreachable!()
                };
                config.routes = self.local_services.http_routes.clone();
                SimulatorConfig::Http(config)
            } else {
                configuration::config_from_fields(
                    kind,
                    &self.local_service_config_fields(kind, cx),
                )?
            },
        };
        profile.validate().map_err(|error| error.user_message())?;
        Ok(profile)
    }

    fn toggle_local_service(&mut self, kind: SimulatorKind, cx: &mut Context<Self>) {
        self.local_services.action_errors.remove(&kind);
        let is_running = self.local_services.instances.contains_key(&kind);
        if !is_running
            && kind == SimulatorKind::Http
            && self.local_services.selected_http_route.is_some()
            && !self.apply_http_route_editor(cx)
        {
            return;
        }
        let profile = if is_running {
            None
        } else {
            match self.local_service_profile(kind, cx) {
                Ok(profile) => Some(profile),
                Err(error) => {
                    self.set_service_action_error(kind, error, cx);
                    return;
                }
            }
        };
        if !self.local_services.pending.insert(kind) {
            return;
        }
        self.schedule_gui_session_save(cx);
        let controller = self.local_services.controller.clone();
        let running_id = self
            .local_services
            .instances
            .get(&kind)
            .map(|instance| instance.id.clone());
        cx.notify();

        let operation = tokio::spawn(async move {
            match running_id {
                Some(simulator_id) => controller
                    .stop(simulator_id)
                    .await
                    .map(|()| None)
                    .map_err(|error| error.user_message()),
                None => controller
                    .start(profile.expect("start requires a profile"))
                    .await
                    .map(Some)
                    .map_err(|error| error.user_message()),
            }
        });
        cx.spawn(async move |this, cx| {
            let result = operation
                .await
                .map_err(|error| format!("Local service task failed: {error}"))
                .and_then(|result| result);
            let _ = this.update(cx, |this, cx| {
                this.local_services.pending.remove(&kind);
                match result {
                    Ok(Some(instance)) => {
                        let endpoint = preferred_endpoint(&instance)
                            .map(|endpoint| endpoint.uri.clone())
                            .unwrap_or_else(|| "local endpoint".to_string());
                        this.local_services.instances.insert(kind, instance);
                        this.set_local_toast_message(
                            format!("{} local service started at {endpoint}", kind.label()),
                            cx,
                        );
                    }
                    Ok(None) => {
                        this.local_services.instances.remove(&kind);
                        this.set_local_toast_message(
                            format!("{} local service stopped", kind.label()),
                            cx,
                        );
                    }
                    Err(error) => this.set_service_action_error(kind, error, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn reset_local_service(&mut self, kind: SimulatorKind, cx: &mut Context<Self>) {
        if !self.local_services.pending.insert(kind) {
            return;
        }
        let Some(simulator_id) = self
            .local_services
            .instances
            .get(&kind)
            .map(|instance| instance.id.clone())
        else {
            self.local_services.pending.remove(&kind);
            self.set_local_error_message("Start the local service first", cx);
            return;
        };
        let controller = self.local_services.controller.clone();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = controller.reset(simulator_id).await;
            let _ = this.update(cx, |this, cx| {
                this.local_services.pending.remove(&kind);
                match result {
                    Ok(instance) => {
                        this.local_services.instances.insert(kind, instance);
                        this.set_local_toast_message(
                            format!("{} runtime reset; saved configuration and observation totals unchanged", kind.label()),
                            cx,
                        );
                    }
                    Err(error) => this.set_local_error_message(error.user_message(), cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn apply_local_service_event(
        &mut self,
        event: SimulatorEvent,
        cx: &mut Context<Self>,
    ) {
        let traffic_only = matches!(&event, SimulatorEvent::Traffic { .. });
        match event {
            SimulatorEvent::PeersChanged {
                simulator_id,
                peers,
            } => {
                if self
                    .local_services
                    .instances
                    .get(&SimulatorKind::Tcp)
                    .is_some_and(|instance| instance.id == simulator_id)
                {
                    self.local_services.tcp_peers = peers.iter().map(ToString::to_string).collect();
                }
            }
            SimulatorEvent::StateChanged { instance } => {
                self.local_services.last_instance_ids.insert(instance.profile.kind, instance.id.to_string());
                if instance.profile.kind == SimulatorKind::Tcp
                    && instance.state != SimulatorState::Ready
                {
                    self.local_services.tcp_peers.clear();
                }
                apply_local_service_state_change(
                    &mut self.local_services.instances,
                    &mut self.local_services.pending,
                    *instance,
                );
            }
            SimulatorEvent::Failed { simulator_id, message } => {
                let kind = simulator_id.and_then(|id| self.local_services.last_instance_ids.iter()
                    .find(|(_,known)| **known == id.to_string()).map(|(kind,_)|*kind));
                if let Some(kind) = kind { self.set_service_action_error(kind, message, cx); }
                else { self.set_local_error_message(message, cx); }
            }
            SimulatorEvent::Lagged { skipped } => {
                self.set_local_error_message(
                    format!("Local service event stream skipped {skipped} updates"),
                    cx,
                );
            }
            SimulatorEvent::Traffic {
                simulator_id,
                sequence,
                direction,
                summary,
            } => {
                let service = self
                    .local_services
                    .instances
                    .values()
                    .find(|instance| instance.id == simulator_id)
                    .map(|instance| instance.profile.kind.label())
                    .unwrap_or("Service")
                    .to_string();
                if self.local_services.logs.len() == 1_000 {
                    self.local_services.logs.pop_front();
                }
                self.local_services.logs.push_back(LocalServiceLogEntry {
                    time: chrono::Local::now().format("%H:%M:%S").to_string(),
                    service,
                    direction: match direction {
                        TrafficDirection::ClientToServer => "Client -> server",
                        TrafficDirection::ServerToClient => "Server -> client",
                        TrafficDirection::System => "System",
                    }
                    .to_string(),
                    summary: crate::gui::retention::clip_text(format!("#{sequence} {summary}")),
                });
                if self.local_services.log_auto_scroll {
                    self.local_services.log_scroll.scroll_to_bottom();
                }
            }
            SimulatorEvent::Reset { simulator_id } => {
                let service = self
                    .local_services
                    .instances
                    .values()
                    .find(|instance| instance.id == simulator_id)
                    .map(|instance| instance.profile.kind.label())
                    .unwrap_or("Service")
                    .to_string();
                self.local_services.logs.push_back(LocalServiceLogEntry {
                    time: chrono::Local::now().format("%H:%M:%S").to_string(),
                    service,
                    direction: "System".to_string(),
                    summary: "Scenario state reset".to_string(),
                });
            }
        }
        crate::gui::retention::trim_oldest(
            &mut self.local_services.logs,
            crate::gui::retention::LOG_ROWS,
            crate::gui::retention::LOG_BYTES,
            |row| row.time.len() + row.service.len() + row.direction.len() + row.summary.len(),
        );
        if traffic_only {
            self.schedule_traffic_redraw(cx);
        } else {
            cx.notify();
        }
    }

}
