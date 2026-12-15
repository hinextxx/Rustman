use super::super::dlt645_workspace::connection::ConnectionFields;
use super::*;
use crate::gui::session::IndustrialSimulatorProfileDraft;
use rustman_iot_api::{DataValue, SimulatorProfile};
use rustman_iot_application::Dlt645WorkspaceDraft;
use std::collections::BTreeMap;

pub(super) fn default_service_connection() -> Dlt645WorkspaceDraft {
    Dlt645WorkspaceDraft {
        port: 0,
        ..Default::default()
    }
}
impl RustmanAppView {
    pub(in crate::gui::views::app_view) fn dlt645_service_settings(
        &self,
        cx: &App,
    ) -> BTreeMap<String, String> {
        let old = self
            .local_services
            .industrial_profiles
            .get(&IndustrialMode::Dlt645)
            .and_then(|profiles| {
                profiles.get(
                    *self
                        .local_services
                        .active_industrial_profiles
                        .get(&IndustrialMode::Dlt645)
                        .unwrap_or(&0),
                )
            })
            .and_then(|profile| profile.settings.get("connection"))
            .cloned();
        let mut settings = self
            .industrial
            .dlt645_service_inputs
            .iter()
            .map(|(key, input)| (key.to_string(), input.read(cx).value().to_string()))
            .collect::<BTreeMap<_, _>>();
        if let Some(old) = old {
            settings.insert("connection".into(), old);
        }
        if let Ok(draft) = self
            .industrial
            .dlt645_service_connection
            .capture(default_service_connection(), cx)
        {
            if let Ok(json) = serde_json::to_string(&draft) {
                settings.insert("connection".into(), json);
            }
        }
        settings
    }
    pub(in crate::gui::views::app_view) fn apply_dlt645_service_settings(
        &mut self,
        profile: &IndustrialSimulatorProfileDraft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if profile.setting("update_interval_ms", "0") != "0" {
            self.set_local_error_message("Legacy meter cycling is disabled. Configure per-point Ramp up with Hold; generators start only on explicit Start.", cx);
        }
        let draft = serde_json::from_str(&profile.setting("connection", ""))
            .unwrap_or_else(|_| default_service_connection());
        self.industrial.dlt645_service_connection = ConnectionFields::new(&draft, window, cx);
        for (key, input) in &self.industrial.dlt645_service_inputs {
            input.update(cx, |input, cx| {
                input.set_value(profile.setting(key, "0"), window, cx)
            });
        }
    }
    pub(in crate::gui::views::app_view) fn toggle_dlt645_simulator(
        &mut self,
        cx: &mut Context<Self>,
    ) {
        if self.industrial.service_pending {
            return;
        }
        let command = if self
            .industrial
            .simulator
            .as_ref()
            .is_some_and(|s| s.protocol == ProtocolId::Dlt645)
        {
            Ok(IndustrialCommand::StopSimulator)
        } else if self.industrial.simulator.is_some() {
            Err("Stop the active industrial service first".into())
        } else {
            self.dlt645_simulator_profile(cx)
                .map(|profile| IndustrialCommand::StartDlt645Simulator { profile })
        };
        match command {
            Ok(command) => {
                self.industrial.service_pending = true;
                if let Err(error) = self.industrial.runtime.send(command) {
                    self.industrial.service_pending = false;
                    self.set_local_error_message(error, cx);
                }
            }
            Err(error) => self.set_local_error_message(error, cx),
        }
        cx.notify();
    }
    pub(in crate::gui::views::app_view) fn dlt645_simulator_profile(
        &self,
        cx: &Context<Self>,
    ) -> Result<SimulatorProfile, String> {
        let draft = self
            .industrial
            .dlt645_service_connection
            .capture(default_service_connection(), cx)?;
        let (devices, points) = self.industrial_simulator_data(IndustrialMode::Dlt645, cx)?;
        let mut options = BTreeMap::new();
        if draft.serial {
            let config = draft.connection()?;
            let rustman_iot_api::dlt645::Dlt645Transport::Serial { settings } = config.transport
            else {
                return Err("Invalid serial service configuration".into());
            };
            options.insert(
                "serial_settings".into(),
                DataValue::Text(serde_json::to_string(&settings).map_err(|e| e.to_string())?),
            );
        }
        for (key, input) in &self.industrial.dlt645_service_inputs {
            options.insert(
                key.to_string(),
                DataValue::Unsigned(
                    input
                        .read(cx)
                        .value()
                        .trim()
                        .parse()
                        .map_err(|_| format!("{key} must be an unsigned integer"))?,
                ),
            );
        }
        let bind = if draft.serial {
            "127.0.0.1:0".into()
        } else {
            let address: std::net::IpAddr = draft
                .host
                .parse()
                .map_err(|_| "Use an explicit loopback IP address")?;
            if !address.is_loopback() {
                return Err("Local meters must bind to loopback".into());
            }
            std::net::SocketAddr::new(address, draft.port).to_string()
        };
        let delay = options
            .get("response_delay_ms")
            .and_then(|v| {
                if let DataValue::Unsigned(n) = v {
                    Some(*n)
                } else {
                    None
                }
            })
            .unwrap_or(0);
        if delay > 10000 {
            return Err("Delay must be 0..10000 ms".into());
        }
        Ok(SimulatorProfile {
            protocol: ProtocolId::Dlt645,
            bind,
            options,
            devices,
            points,
        })
    }
    }
