//! Pure deterministic local-fixture policy; clocks and writes belong to the host.
mod ramp;
mod scalar;
pub mod control;
pub mod energy;
pub mod editor;

use ramp::Ramp;
use rustman_iot_api::{
    simulation::{SimulationAction, SimulationPhase, SimulationRule, MAX_SEQUENCE_VALUES},
    DataValue,
};
use scalar::Kind;

#[derive(Clone, Debug)]
enum Evaluator {
    Static,
    Toggle(bool),
    Ramp(Ramp),
    Sequence(Vec<DataValue>, bool),
}

#[derive(Clone, Debug)]
pub struct Generator {
    kind: Option<Kind>,
    initial: DataValue,
    evaluator: Evaluator,
    interval: u64,
    phase: SimulationPhase,
    elapsed: u64,
    started: u64,
    ordinal: u64,
}

#[derive(Clone, Debug)]
pub struct GeneratedSample {
    pub value: DataValue,
    pub ordinal: u64,
    pub skipped: u64,
    pub completed: bool,
}

impl Generator {
    pub fn action_available(phase: SimulationPhase, dynamic: bool, action: &SimulationAction) -> bool {
        match action {
            SimulationAction::Start => phase == SimulationPhase::Ready && dynamic,
            SimulationAction::Pause => phase == SimulationPhase::Running,
            SimulationAction::Resume => phase == SimulationPhase::Paused,
            SimulationAction::Reset => phase != SimulationPhase::Running,
            SimulationAction::SetValue { .. } => matches!(phase,
                SimulationPhase::Ready | SimulationPhase::Paused | SimulationPhase::Completed),
        }
    }

    /// Compiles a bounded rule and validates all scalar parameters.
    /// # Errors
    /// Rejects invalid types, intervals, ranges and sequences.
    pub fn new(
        data_type: &str,
        initial: DataValue,
        rule: &SimulationRule,
        minimum_interval: u64,
    ) -> Result<Self, String> {
        let kind = Kind::from_name(data_type);
        let initial = if let Some(kind) = kind {
            kind.normalize(initial)?
        } else {
            initial
        };
        let interval = rule.interval_ms().unwrap_or(0);
        if interval != 0 && !(minimum_interval.max(100)..=60_000).contains(&interval) {
            return Err(format!(
                "Interval must be {}..60000 ms",
                minimum_interval.max(100)
            ));
        }
        if rule.interval_ms() == Some(0) {
            return Err("Dynamic interval cannot be zero".into());
        }
        let evaluator = if matches!(rule, SimulationRule::Static) {
            Evaluator::Static
        } else {
            let kind = kind.ok_or("Automatic changes require a supported scalar type")?;
            kind.validate(&initial)?;
            match rule {
                SimulationRule::Static => unreachable!(),
                SimulationRule::Toggle { .. } => match initial {
                    DataValue::Boolean(n) => Evaluator::Toggle(n),
                    _ => return Err("Toggle requires bool".into()),
                },
                SimulationRule::Ramp {
                    step,
                    minimum,
                    maximum,
                    decreasing,
                    wrap,
                    ..
                } => {
                    let (minimum, maximum, step) = (
                        kind.parse(minimum)?,
                        kind.parse(maximum)?,
                        kind.parse(step)?,
                    );
                    kind.validate_step(&minimum, &maximum, &step)?;
                    Evaluator::Ramp(Ramp::new(
                        kind.number(&initial)?,
                        kind.number(&minimum)?,
                        kind.number(&maximum)?,
                        kind.number(&step)?,
                        *decreasing,
                        *wrap,
                    )?)
                }
                SimulationRule::Sequence { values, repeat, .. } => {
                    if values.is_empty() || values.len() > MAX_SEQUENCE_VALUES {
                        return Err("Sequence requires 1..64 values".into());
                    }
                    Evaluator::Sequence(
                        values
                            .iter()
                            .map(|s| kind.parse(s))
                            .collect::<Result<_, _>>()?,
                        *repeat,
                    )
                }
            }
        };
        Ok(Self {
            kind,
            initial,
            evaluator,
            interval,
            phase: SimulationPhase::Ready,
            elapsed: 0,
            started: 0,
            ordinal: 0,
        })
    }

    pub fn phase(&self) -> SimulationPhase {
        self.phase
    }
    pub fn is_dynamic(&self) -> bool {
        !matches!(self.evaluator, Evaluator::Static)
    }
    pub fn fault(&mut self) {
        self.phase = SimulationPhase::Faulted;
    }

    /// Prepare on a clone; commit it only after the local model acknowledges the write.
    /// # Errors
    /// Rejects invalid transitions and manual values with an incompatible type.
    pub fn control(
        &mut self,
        action: &SimulationAction,
        now_ms: u64,
    ) -> Result<Option<DataValue>, String> {
        if !Self::action_available(self.phase, self.is_dynamic(), action) {
            return Err("Action is unavailable in the current generator state; pause before manual changes".into());
        }
        match action {
            SimulationAction::Start => {
                self.phase = SimulationPhase::Running;
                self.started = now_ms;
                self.elapsed = 0;
                self.ordinal = 0;
                Ok(Some(self.initial.clone()))
            }
            SimulationAction::Pause => {
                self.elapsed = self.active_elapsed(now_ms);
                self.phase = SimulationPhase::Paused;
                Ok(None)
            }
            SimulationAction::Resume => {
                self.started = now_ms;
                self.phase = SimulationPhase::Running;
                Ok(None)
            }
            SimulationAction::Reset => {
                self.phase = SimulationPhase::Ready;
                self.elapsed = 0;
                self.ordinal = 0;
                Ok(Some(self.initial.clone()))
            }
            SimulationAction::SetValue { value } => {
                if let Some(kind) = self.kind {
                    kind.validate(value)?;
                }
                Ok(Some(value.clone()))
            }
        }
    }

    fn active_elapsed(&self, now: u64) -> u64 {
        self.elapsed
            .saturating_add(if self.phase == SimulationPhase::Running {
                now.saturating_sub(self.started)
            } else {
                0
            })
    }

    /// Evaluate only the latest due sample; missed periods are never replayed.
    /// # Errors
    /// Reports numeric evaluation failures rather than applying an invalid value.
    pub fn due(&self, now: u64) -> Result<Option<GeneratedSample>, String> {
        if self.phase != SimulationPhase::Running || self.interval == 0 {
            return Ok(None);
        }
        let ordinal = self.active_elapsed(now) / self.interval;
        if ordinal <= self.ordinal {
            return Ok(None);
        }
        let (value, completed) = match &self.evaluator {
            Evaluator::Static => return Ok(None),
            Evaluator::Toggle(initial) => {
                (DataValue::Boolean(*initial ^ (ordinal % 2 == 1)), false)
            }
            Evaluator::Ramp(ramp) => {
                let (n, done) = ramp.at(ordinal);
                (self.kind.ok_or("Missing scalar kind")?.value(n)?, done)
            }
            Evaluator::Sequence(values, repeat) => {
                let len = u64::try_from(values.len()).map_err(|_| "Sequence size overflow")?;
                let index = if *repeat {
                    (ordinal - 1) % len
                } else {
                    (ordinal - 1).min(len - 1)
                };
                (
                    values[usize::try_from(index).map_err(|_| "Sequence index overflow")?].clone(),
                    !repeat && ordinal >= len,
                )
            }
        };
        Ok(Some(GeneratedSample {
            value,
            ordinal,
            skipped: ordinal - self.ordinal - 1,
            completed,
        }))
    }

    pub fn acknowledge(&mut self, sample: &GeneratedSample) {
        self.ordinal = sample.ordinal;
        if sample.completed {
            self.phase = SimulationPhase::Completed;
        }
    }
}
