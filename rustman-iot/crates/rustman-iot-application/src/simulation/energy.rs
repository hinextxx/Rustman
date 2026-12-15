//! Bounded cumulative meter policy. BCD framing stays in the upstream codec.
use rustman_iot_api::simulation::SimulationRule;

/// # Errors
/// Rejects non-finite, negative, oversized or sub-cent precision energy values.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
pub fn centi_kwh(value: f64) -> Result<u64, String> {
    let scaled = value * 100.;
    if !scaled.is_finite()
        || !(0.0..=99_999_999.0).contains(&scaled)
        || (scaled - scaled.round()).abs() > 0.000_001
    {
        return Err("Energy must be 0..999999.99 kWh with at most two decimals".into());
    }
    Ok(scaled.round() as u64)
}

/// # Errors
/// Energy generation only increases and holds at its bound; no wrapping or sequences.
pub fn validate(initial: f64, rule: &SimulationRule) -> Result<(), String> {
    centi_kwh(initial)?;
    match rule {
        SimulationRule::Static => Ok(()),
        SimulationRule::Ramp {
            decreasing: false,
            wrap: false,
            step,
            minimum,
            maximum,
            interval_ms,
        } => {
            let parse = |value: &str| {
                value
                    .parse::<f64>()
                    .map_err(|_| "Invalid energy number".to_string())
                    .and_then(centi_kwh)
            };
            let (step, minimum, maximum, initial) = (
                parse(step)?,
                parse(minimum)?,
                parse(maximum)?,
                centi_kwh(initial)?,
            );
            if step == 0
                || minimum > initial
                || initial > maximum
                || !(500..=60_000).contains(interval_ms)
            {
                return Err("Energy requires a positive cent-precision step, valid seed bounds and 500..60000 ms interval".into());
            }
            Ok(())
        }
        _ => Err("Cumulative energy supports only Ramp up with Hold or Static".into()),
    }
}
