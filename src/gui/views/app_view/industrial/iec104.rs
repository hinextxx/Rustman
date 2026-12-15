use super::*;

impl RustmanAppView {
    pub(in crate::gui::views::app_view) fn toggle_iec104_simulator(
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
            .is_some_and(|s| s.protocol == ProtocolId::Iec104)
        {
            IndustrialCommand::StopSimulator
        } else {
            if self.industrial.simulator.is_some() {
                self.set_local_error_message("Stop the active industrial service first", cx);
                return;
            }
            let (devices, points) = match self.industrial_simulator_data(IndustrialMode::Iec104, cx)
            {
                Ok(data) => data,
                Err(error) => {
                    self.set_local_error_message(error, cx);
                    return;
                }
            };
            let mut options = std::collections::BTreeMap::new();
            {
                let key = "quality";
                let text = self.industrial.iec104_station_inputs[key].read(cx).value();
                let number = match text.trim().parse::<u64>() {
                    Ok(value) => value,
                    Err(_) => {
                        self.set_local_error_message(
                            format!("{key} must be an unsigned integer"),
                            cx,
                        );
                        return;
                    }
                };
                options.insert(key.into(), rustman_iot_api::DataValue::Unsigned(number));
            }
            options.insert(
                "allow_controls".into(),
                rustman_iot_api::DataValue::Boolean(self.industrial.iec104_station_controls),
            );
            IndustrialCommand::StartIec104Simulator {
                profile: rustman_iot_api::SimulatorProfile {
                    protocol: ProtocolId::Iec104,
                    bind: self
                        .industrial
                        .iec104_simulator_bind
                        .read(cx)
                        .value()
                        .trim()
                        .to_string(),
                    options,
                    devices,
                    points,
                },
            }
        };
        self.industrial.service_pending = true;
        if let Err(error) = self.industrial.runtime.send(command) {
            self.industrial.service_pending = false;
            self.set_local_error_message(error, cx);
        }
        cx.notify();
    }

    }
