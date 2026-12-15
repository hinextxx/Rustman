use rustman_iot_api::DataValue;

#[derive(Clone, Copy, Debug)]
pub(super) enum Kind {
    Bool,
    Signed(u8),
    Unsigned(u8),
    Float(u8),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Number {
    Integer(i128),
    Float(f64),
}

impl Kind {
    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "bool" | "boolean" => Self::Bool,
            "byte" | "uint8" => Self::Unsigned(8),
            "uint16" => Self::Unsigned(16),
            "uint32" => Self::Unsigned(32),
            "uint64" => Self::Unsigned(64),
            "double-point" => Self::Unsigned(2),
            "sbyte" | "int8" => Self::Signed(8),
            "int16" => Self::Signed(16),
            "int32" | "dint" => Self::Signed(32),
            "int64" => Self::Signed(64),
            "float" | "float32" | "real" => Self::Float(32),
            "double" | "float64" => Self::Float(64),
            _ => return None,
        })
    }

    pub fn parse(self, text: &str) -> Result<DataValue, String> {
        if text.len() > 128 {
            return Err("Scalar exceeds 128 characters".into());
        }
        let text = text.trim();
        let value = match self {
            Self::Bool => DataValue::Boolean(text.parse().map_err(|_| "Use true or false")?),
            Self::Signed(_) => {
                DataValue::Signed(text.parse().map_err(|_| "Invalid signed integer")?)
            }
            Self::Unsigned(_) => {
                DataValue::Unsigned(text.parse().map_err(|_| "Invalid unsigned integer")?)
            }
            Self::Float(_) => {
                DataValue::Float(text.parse().map_err(|_| "Invalid floating-point number")?)
            }
        };
        self.normalize(value)
    }

    #[allow(clippy::cast_possible_truncation)] // Float32 rules use the same precision as the local target.
    pub fn normalize(self, value: DataValue) -> Result<DataValue, String> {
        self.validate(&value)?;
        Ok(match (self, value) {
            (Self::Float(32), DataValue::Float(n)) => DataValue::Float(f64::from(n as f32)),
            (_, value) => value,
        })
    }

    #[allow(clippy::cast_possible_truncation)]
    pub fn validate_step(
        self,
        low: &DataValue,
        high: &DataValue,
        step: &DataValue,
    ) -> Result<(), String> {
        if let (
            Self::Float(32),
            DataValue::Float(low),
            DataValue::Float(high),
            DataValue::Float(step),
        ) = (self, low, high, step)
        {
            let (low, high, step) = (*low as f32, *high as f32, *step as f32);
            if low + step <= low || high - step >= high {
                return Err("Ramp step is too small for float32 bounds".into());
            }
        }
        Ok(())
    }

    pub fn validate(self, value: &DataValue) -> Result<(), String> {
        match (self, value) {
            (Self::Bool, DataValue::Boolean(_)) => Ok(()),
            (Self::Signed(bits), _) => {
                let n = integer(value)?;
                if (-(1i128 << (bits - 1))..(1i128 << (bits - 1))).contains(&n) {
                    Ok(())
                } else {
                    Err("Value exceeds signed type range".into())
                }
            }
            (Self::Unsigned(bits), _) => {
                let n = integer(value)?;
                if (0..(1i128 << bits)).contains(&n) {
                    Ok(())
                } else {
                    Err("Value exceeds unsigned type range".into())
                }
            }
            (Self::Float(bits), DataValue::Float(n))
                if n.is_finite() && (bits == 64 || n.abs() <= f64::from(f32::MAX)) =>
            {
                Ok(())
            }
            _ => Err("Value does not match the scalar type or is not finite".into()),
        }
    }

    pub fn number(self, value: &DataValue) -> Result<Number, String> {
        self.validate(value)?;
        match value {
            DataValue::Signed(_) | DataValue::Unsigned(_) => Ok(Number::Integer(integer(value)?)),
            DataValue::Float(n) => Ok(Number::Float(*n)),
            _ => Err("Ramp requires a numeric scalar".into()),
        }
    }

    pub fn value(self, number: Number) -> Result<DataValue, String> {
        let value = match (self, number) {
            (Self::Signed(_), Number::Integer(n)) => {
                DataValue::Signed(i64::try_from(n).map_err(|_| "Signed overflow")?)
            }
            (Self::Unsigned(_), Number::Integer(n)) => {
                DataValue::Unsigned(u64::try_from(n).map_err(|_| "Unsigned overflow")?)
            }
            (Self::Float(_), Number::Float(n)) => DataValue::Float(n),
            _ => return Err("Numeric kind changed".into()),
        };
        self.normalize(value)
    }
}

fn integer(value: &DataValue) -> Result<i128, String> {
    match value {
        DataValue::Signed(n) => Ok(i128::from(*n)),
        DataValue::Unsigned(n) => Ok(i128::from(*n)),
        _ => Err("Expected an integer without floating-point conversion".into()),
    }
}
