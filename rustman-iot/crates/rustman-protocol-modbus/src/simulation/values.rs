use rustman_iot_api::{DataValue, SimulatorDataPoint};

pub(super) fn layout(p: &SimulatorDataPoint) -> Result<(&str, bool), String> {
    let order = match p.options.get("word_order") {
        None => "big",
        Some(DataValue::Text(order)) if matches!(order.as_str(), "big" | "little") => {
            order.as_str()
        }
        _ => return Err("Word order must be big or little".into()),
    };
    let swap = match p.options.get("byte_swap") {
        None => false,
        Some(DataValue::Boolean(swap)) => *swap,
        _ => return Err("Byte swap must be boolean".into()),
    };
    Ok((order, swap))
}

pub(crate) fn registers(p: &SimulatorDataPoint, value: &DataValue) -> Result<Vec<u16>, String> {
    let (order, swap) = layout(p)?;
    macro_rules! integer {
        ($t:ty) => {{
            let value = match value {
                DataValue::Signed(n) => i128::from(*n),
                DataValue::Unsigned(n) => i128::from(*n),
                _ => return Err("Expected integer register value".into()),
            };
            <$t>::try_from(value)
                .map_err(|_| "Register value is outside its type range")?
                .to_be_bytes()
                .to_vec()
        }};
    }
    let bytes = match p.data_type.as_str() {
        "uint16" => integer!(u16),
        "int16" => integer!(i16),
        "uint32" => integer!(u32),
        "int32" => integer!(i32),
        "uint64" => integer!(u64),
        "int64" => integer!(i64),
        "float32" => {
            let DataValue::Float(n) = value else {
                return Err("Expected float32".into());
            };
            if !n.is_finite() || n.abs() > f64::from(f32::MAX) {
                return Err("Invalid float32".into());
            }
            #[allow(clippy::cast_possible_truncation)]
            {
                (*n as f32).to_be_bytes().to_vec()
            }
        }
        "float64" => {
            let DataValue::Float(n) = value else {
                return Err("Expected float64".into());
            };
            if !n.is_finite() {
                return Err("Invalid float64".into());
            }
            n.to_be_bytes().to_vec()
        }
        _ => return Err("Register type must be uint/int 16/32/64 or float32/64".into()),
    };
    let mut words = bytes
        .chunks_exact(2)
        .map(|b| {
            if swap {
                u16::from_le_bytes([b[0], b[1]])
            } else {
                u16::from_be_bytes([b[0], b[1]])
            }
        })
        .collect::<Vec<_>>();
    if order == "little" {
        words.reverse();
    }
    Ok(words)
}
