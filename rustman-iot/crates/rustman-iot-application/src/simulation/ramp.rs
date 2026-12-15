use super::scalar::Number;

#[derive(Clone, Debug)]
pub(super) struct Ramp {
    initial: Number,
    minimum: Number,
    maximum: Number,
    step: Number,
    decreasing: bool,
    wrap: bool,
}

impl Ramp {
    pub fn new(
        initial: Number,
        minimum: Number,
        maximum: Number,
        step: Number,
        decreasing: bool,
        wrap: bool,
    ) -> Result<Self, String> {
        let valid = match (initial, minimum, maximum, step) {
            (Number::Integer(i), Number::Integer(lo), Number::Integer(hi), Number::Integer(s)) => {
                lo < hi && (lo..=hi).contains(&i) && s > 0
            }
            (Number::Float(i), Number::Float(lo), Number::Float(hi), Number::Float(s)) => {
                lo < hi
                    && (lo..=hi).contains(&i)
                    && s > 0.0
                    && (hi - lo).is_finite()
                    && ((hi - lo) / s).is_finite()
                    && lo + s > lo
                    && hi - s < hi
            }
            _ => false,
        };
        if !valid {
            return Err("Ramp needs ordered finite bounds, a representable positive step and an initial value inside the bounds".into());
        }
        Ok(Self {
            initial,
            minimum,
            maximum,
            step,
            decreasing,
            wrap,
        })
    }

    pub fn at(&self, ordinal: u64) -> (Number, bool) {
        match (self.initial, self.minimum, self.maximum, self.step) {
            (
                Number::Integer(i),
                Number::Integer(lo),
                Number::Integer(hi),
                Number::Integer(step),
            ) => {
                let distance = if self.decreasing { i - lo } else { hi - i };
                let first = distance / step + 1;
                let n = i128::from(ordinal);
                let done = !self.wrap && n >= (distance + step - 1) / step;
                let value = if !self.wrap && done {
                    if self.decreasing {
                        lo
                    } else {
                        hi
                    }
                } else {
                    let (base, count) = if self.wrap && n >= first {
                        (
                            if self.decreasing { hi } else { lo },
                            (n - first) % ((hi - lo) / step + 1),
                        )
                    } else {
                        (i, n)
                    };
                    if self.decreasing {
                        base - count * step
                    } else {
                        base + count * step
                    }
                };
                (Number::Integer(value), done)
            }
            (Number::Float(i), Number::Float(lo), Number::Float(hi), Number::Float(step)) => {
                let (value, done) = self.float_at(i, lo, hi, step, ordinal);
                (Number::Float(value), done)
            }
            _ => unreachable!("numeric kinds validated during construction"),
        }
    }

    #[allow(clippy::cast_precision_loss)] // Floating generators have floating precision; integer paths never cast.
    fn float_at(&self, initial: f64, low: f64, high: f64, step: f64, ordinal: u64) -> (f64, bool) {
        let distance = if self.decreasing {
            initial - low
        } else {
            high - initial
        };
        let first = (distance / step).floor() + 1.0;
        let n = ordinal as f64;
        let done = !self.wrap && n >= (distance / step).ceil();
        if done {
            return (if self.decreasing { low } else { high }, true);
        }
        let (base, count) = if self.wrap && n >= first {
            (
                if self.decreasing { high } else { low },
                (n - first) % (((high - low) / step).floor() + 1.0),
            )
        } else {
            (initial, n)
        };
        (
            (if self.decreasing {
                base - count * step
            } else {
                base + count * step
            })
            .clamp(low, high),
            false,
        )
    }
}
