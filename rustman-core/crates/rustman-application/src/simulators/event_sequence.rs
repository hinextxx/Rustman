//! Finite manual service emission. No retries, schedules, client setup or persisted peer IDs.
use super::{
    LocalSimulators,
    event_presets::{self, EventPreset},
};
use crate::simulator::{
    LiveEventTarget, LiveServiceEvent, SimulatorError, SimulatorEvent, SimulatorId, SimulatorKind,
    SimulatorState,
};
use std::time::Duration;
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;

#[derive(Clone, Debug)]
pub struct EventStep {
    pub delay_ms: u64,
    pub event: LiveServiceEvent,
}
#[derive(Clone, Debug, Default)]
pub struct EventSequence {
    pub steps: Vec<EventStep>,
}
impl EventSequence {
    pub fn validate(&self, kind: SimulatorKind) -> Result<(), SimulatorError> {
        let invalid = |message: &str| SimulatorError::InvalidConfiguration(message.into());
        if self.steps.is_empty() || self.steps.len() > 16 {
            return Err(invalid("Choose 1..16 finite event steps"));
        }
        if self.steps.iter().any(|step| step.delay_ms > 30_000)
            || self.steps.iter().map(|step| step.delay_ms).sum::<u64>() > 60_000
        {
            return Err(invalid(
                "Delays are limited to 30 seconds per step and 60 seconds total",
            ));
        }
        event_presets::validate(
            kind,
            &self
                .steps
                .iter()
                .enumerate()
                .map(|(index, step)| EventPreset {
                    name: format!("Step {}", index + 1),
                    event: step.event.clone(),
                })
                .collect::<Vec<_>>(),
        )
        .map_err(|error| invalid(&error.to_string()))
    }
}
#[derive(Clone, Debug, Default)]
pub struct SequenceProgress {
    pub queued_steps: usize,
    pub total_steps: usize,
    pub receivers: usize,
}
#[derive(Clone, Debug)]
pub enum SequenceEnd {
    Completed,
    Stopped,
    Failed(String),
}
#[derive(Clone, Debug)]
pub struct SequenceReport {
    pub progress: SequenceProgress,
    pub end: SequenceEnd,
    /// Cancellation or failure raced one queue-admission command; it is never retried.
    pub uncertain_step: bool,
}
impl SequenceReport {
    pub fn summary(&self) -> String {
        let end = match &self.end {
            SequenceEnd::Completed => "Completed".to_owned(),
            SequenceEnd::Stopped => "Stopped".to_owned(),
            SequenceEnd::Failed(reason) => format!("Stopped: {reason}"),
        };
        format!(
            "{end}. {}/{} steps queued for {} captured receivers. {}Queue admission is not delivery confirmation; no retry.",
            self.progress.queued_steps,
            self.progress.total_steps,
            self.progress.receivers,
            if self.uncertain_step {
                "The last attempted step may be partially queued. "
            } else {
                ""
            }
        )
    }
}
impl LocalSimulators {
    pub async fn run_event_sequence(
        &self,
        id: SimulatorId,
        kind: SimulatorKind,
        sequence: EventSequence,
        target: LiveEventTarget,
        cancellation: CancellationToken,
        progress: watch::Sender<SequenceProgress>,
    ) -> Result<SequenceReport, SimulatorError> {
        sequence.validate(kind)?;
        target.validate()?;
        let mut events = self.0.subscribe();
        let mut state = SequenceProgress {
            total_steps: sequence.steps.len(),
            ..Default::default()
        };
        let stopped = async {
            loop {
                match events.recv().await {
                    Some(SimulatorEvent::StateChanged { instance })
                        if instance.id == id && instance.state != SimulatorState::Ready =>
                    {
                        return "Service stopped or changed".to_owned();
                    }
                    Some(SimulatorEvent::Reset { simulator_id }) if simulator_id == id => {
                        return "Service reset".to_owned();
                    }
                    Some(SimulatorEvent::Failed { simulator_id, .. })
                        if simulator_id.as_ref().is_none_or(|value| value == &id) =>
                    {
                        return "Service failed".to_owned();
                    }
                    Some(SimulatorEvent::Lagged { .. }) | None => {
                        return "Service lifecycle stream unavailable".to_owned();
                    }
                    _ => {}
                }
            }
        };
        tokio::pin!(stopped);
        let snapshot = tokio::select! {
            biased;
            _ = cancellation.cancelled() => return Ok(SequenceReport { progress: state, end: SequenceEnd::Stopped, uncertain_step: false }),
            reason = &mut stopped => return Ok(SequenceReport { progress: state, end: SequenceEnd::Failed(reason), uncertain_step: false }),
            result = tokio::time::timeout(Duration::from_secs(5), self.live_peers(id.clone())) => result.map_err(|_| SimulatorError::Runtime("Peer inventory timed out; no sequence started".into()))??,
        };
        if snapshot.simulator_id != id {
            return Err(SimulatorError::Runtime(
                "Peer inventory identity mismatch".into(),
            ));
        }
        let peer_ids = match target {
            LiveEventTarget::All => {
                if snapshot.total != snapshot.peer_ids.len() {
                    return Err(SimulatorError::InvalidConfiguration(
                        "Too many peers for a finite sequence; select at most 128 explicitly"
                            .into(),
                    ));
                }
                snapshot.peer_ids
            }
            LiveEventTarget::Selected { peer_ids } => {
                if peer_ids.iter().any(|id| !snapshot.peer_ids.contains(id)) {
                    return Err(SimulatorError::InvalidConfiguration(
                        "A selected peer is unavailable; no sequence started".into(),
                    ));
                }
                peer_ids
            }
        };
        let target = LiveEventTarget::Selected { peer_ids };
        target.validate()?;
        state.receivers = target.selected_count().unwrap_or_default();
        progress.send_replace(state.clone());
        for step in sequence.steps {
            tokio::select! {
                biased;
                _ = cancellation.cancelled() => return Ok(SequenceReport { progress: state, end: SequenceEnd::Stopped, uncertain_step: false }),
                reason = &mut stopped => return Ok(SequenceReport { progress: state, end: SequenceEnd::Failed(reason), uncertain_step: false }),
                _ = tokio::time::sleep(Duration::from_millis(step.delay_ms)) => {}
            }
            let result = tokio::select! {
                biased;
                _ = cancellation.cancelled() => return Ok(SequenceReport { progress: state, end: SequenceEnd::Stopped, uncertain_step: true }),
                reason = &mut stopped => return Ok(SequenceReport { progress: state, end: SequenceEnd::Failed(reason), uncertain_step: true }),
                result = tokio::time::timeout(Duration::from_secs(5), self.send_live_event_to(id.clone(), step.event, target.clone())) => result,
            };
            match result {
                Ok(Ok(receivers)) if receivers == state.receivers => {
                    state.queued_steps += 1;
                    progress.send_replace(state.clone());
                }
                result => {
                    let message = match result {
                        Ok(Err(error)) => error.user_message(),
                        Err(_) => "Queue admission timed out".into(),
                        _ => "Receiver count changed".into(),
                    };
                    return Ok(SequenceReport {
                        progress: state,
                        end: SequenceEnd::Failed(message),
                        uncertain_step: true,
                    });
                }
            }
        }
        Ok(SequenceReport {
            progress: state,
            end: SequenceEnd::Completed,
            uncertain_step: false,
        })
    }
}
