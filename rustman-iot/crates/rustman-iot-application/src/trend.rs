//! Bounded, non-persistent display history. Collection never performs I/O.
use rustman_iot_api::DataValue;
use std::collections::VecDeque;

pub const MAX_TREND_SAMPLES: usize = 128;

#[derive(Clone, Debug, PartialEq)]
pub struct TrendSample {
    pub received_ms: u128,
    pub value: f64,
}

/// Retains only the latest contiguous segment; missing values are never joined.
#[derive(Default)]
pub struct TrendHistory {
    samples: VecDeque<TrendSample>,
    last_received: Option<u128>,
    gap: Option<String>,
    evicted: u64,
    interruptions: u64,
    last_interruption: Option<String>,
}

impl TrendHistory {
    pub fn samples(&self) -> &VecDeque<TrendSample> { &self.samples }
    pub fn gap_reason(&self) -> Option<&str> { self.gap.as_deref() }
    pub fn evicted_samples(&self) -> u64 { self.evicted }
    pub fn interruptions(&self) -> u64 { self.interruptions }
    pub fn last_interruption(&self) -> Option<&str> { self.last_interruption.as_deref() }

    pub fn break_segment(&mut self, reason: &str) {
        if !self.samples.is_empty() {
            self.interruptions = self.interruptions.saturating_add(1);
            self.last_interruption = Some(reason.chars().take(160).collect());
        }
        self.samples.clear();
        self.last_received = None;
        // Error details belong in the existing status table, not a second unbounded log.
        self.gap = Some(reason.chars().take(160).collect());
    }

    pub fn record(&mut self, received_ms: u128, value: Option<&DataValue>) {
        let Some(value) = value.and_then(chart_value) else {
            self.break_segment("No good numeric scalar; waiting for new samples");
            return;
        };
        if self.last_received == Some(received_ms) { return; }
        if self.last_received.is_some_and(|previous| received_ms < previous) {
            self.break_segment("Receive clock moved backwards");
        }
        self.last_received = Some(received_ms);
        self.gap = None;
        if self.samples.len() == MAX_TREND_SAMPLES {
            self.samples.pop_front();
            self.evicted = self.evicted.saturating_add(1);
        }
        self.samples.push_back(TrendSample { received_ms, value });
    }
}

/// Refuse large integers rather than silently rounding exact device values.
#[expect(clippy::cast_precision_loss, reason = "Integer branches admit only the exact f64 integer range")]
fn chart_value(value: &DataValue) -> Option<f64> {
    const EXACT_INTEGER: u64 = 1 << 53;
    let number = match value {
        DataValue::Unsigned(value) if *value <= EXACT_INTEGER => *value as f64,
        DataValue::Signed(value) if value.unsigned_abs() <= EXACT_INTEGER => *value as f64,
        DataValue::Float(value) => *value,
        DataValue::Boolean(value) => u8::from(*value).into(),
        DataValue::List(values) if values.len() == 1 && !matches!(values[0], DataValue::List(_)) => return chart_value(&values[0]),
        _ => return None,
    };
    // The chart's pixel scale uses f32. Extreme scientific ranges need a different axis.
    (number.is_finite() && (number == 0. || (1e-30..=1e30).contains(&number.abs()))).then_some(number)
}
