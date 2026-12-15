use super::*;

pub(super) async fn start_configured(
    state: &mut RuntimeState,
    events: &EventSender,
    profile: SimulatorProfile,
) -> Result<(), String> {
    if state.simulator_id.is_some() {
        return Err("Stop the active industrial simulator first".into());
    }
    state.ensure_protocol(&profile.protocol)?;
    match state
        .request(BackendCommand::StartConfiguredSimulator { profile })
        .await?
    {
        BackendResult::SimulatorStarted(info) => {
            state.track_started_simulator(&info);
            let _ = events.send(IndustrialEvent::SimulatorStarted(info)).await;
            Ok(())
        }
        _ => Err("Invalid industrial service response".into()),
    }
}
