use crate::SimulatorError;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HttpSequenceStep {
    pub status: u16,
    pub body: String,
    #[serde(default)]
    pub delay_ms: u64,
}
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HttpSequenceExhaustion {
    #[default]
    HoldLast,
    StopMatching,
}
pub fn validate_http_sequence(steps: &[HttpSequenceStep]) -> Result<(), SimulatorError> {
    if steps.len() > 16 || steps.iter().map(|s|s.body.len()).sum::<usize>() > 2 * 1024 * 1024
        || steps.iter().any(|s| !(100..=599).contains(&s.status) || s.delay_ms > 30000) {
        return Err(SimulatorError::InvalidConfiguration("HTTP sequences allow 16 replies, 2 MiB combined body, status 100-599 and delay 0-30000 ms".into()));
    }
    Ok(())
}
