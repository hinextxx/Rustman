//! Exact integer comparisons and explicitly bounded floating-point tolerances.
use serde::{Deserialize, Serialize};
use serde_json::Number;
use std::cmp::Ordering;

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum NumericCheck {
    Compare {
        comparison: NumericComparison,
        value: Number,
    },
    Range {
        min: Number,
        max: Number,
    },
    Approx {
        value: Number,
        absolute: Number,
        relative: Number,
    },
}

#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum NumericComparison {
    Equals,
    Less,
    LessOrEqual,
    Greater,
    GreaterOrEqual,
}

fn integer(value: &Number) -> Option<i128> {
    value
        .as_i64()
        .map(i128::from)
        .or_else(|| value.as_u64().map(i128::from))
}

fn safe_float(value: &Number) -> Option<f64> {
    if integer(value).is_some_and(|i| i.abs() > (1_i128 << 53)) {
        return None;
    }
    value.as_f64().filter(|v| v.is_finite())
}

pub fn compare(left: &Number, right: &Number) -> Option<Ordering> {
    match (integer(left), integer(right)) {
        (Some(left), Some(right)) => Some(left.cmp(&right)),
        _ => safe_float(left)?.partial_cmp(&safe_float(right)?),
    }
}

impl NumericCheck {
    pub fn validate(&self) -> Result<(), String> {
        match self {
            Self::Compare { .. } => Ok(()),
            Self::Range { min, max } if compare(min, max).is_some_and(|o| !o.is_gt()) => Ok(()),
            Self::Approx {
                value,
                absolute,
                relative,
            } => {
                let values = [value, absolute, relative].map(safe_float);
                if let [Some(v), Some(a), Some(r)] = values {
                    if a >= 0.0 && r >= 0.0 && (r * v.abs()).is_finite() {
                        return Ok(());
                    }
                }
                Err(
                    "Tolerance requires safely representable finite numbers and nonnegative bounds"
                        .into(),
                )
            }
            _ => Err("Numeric range requires comparable ordered bounds".into()),
        }
    }

    /// None rejects comparisons that would silently lose integer precision.
    pub fn evaluate(&self, actual: &Number) -> Option<bool> {
        match self {
            Self::Compare { comparison, value } => {
                let order = compare(actual, value)?;
                Some(match comparison {
                    NumericComparison::Equals => order.is_eq(),
                    NumericComparison::Less => order.is_lt(),
                    NumericComparison::LessOrEqual => !order.is_gt(),
                    NumericComparison::Greater => order.is_gt(),
                    NumericComparison::GreaterOrEqual => !order.is_lt(),
                })
            }
            Self::Range { min, max } => {
                Some(!compare(actual, min)?.is_lt() && !compare(actual, max)?.is_gt())
            }
            Self::Approx {
                value,
                absolute,
                relative,
            } => {
                let difference = (safe_float(actual)? - safe_float(value)?).abs();
                let tolerance =
                    safe_float(absolute)?.max(safe_float(relative)? * safe_float(value)?.abs());
                Some(difference.is_finite() && tolerance.is_finite() && difference <= tolerance)
            }
        }
    }
}
