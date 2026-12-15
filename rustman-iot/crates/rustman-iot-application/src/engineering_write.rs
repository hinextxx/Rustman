//! Scalar authoring policy over the existing raw write and point-decoding APIs.
use crate::{is_modbus, preview_point_write, Point, PointWritePreview};
use rustman_iot_api::ProtocolId;

/// Prepares one scalar write without executing it.
///
/// # Errors
/// Rejects unsupported points, invalid scalar values and invalid write previews.
pub fn preview_engineering_write(point: &Point, protocol: &ProtocolId, text: &str, verify: bool) -> Result<PointWritePreview, String> {
    if !is_modbus(protocol) || point.count != 1 {
        return Err("Typed writes currently require one Modbus scalar; use explicit Raw mode for arrays or other protocols".into());
    }
    if point.scale != "1" || point.offset != "0" {
        return Err("Scaled engineering writes are not qualified; use explicit raw registers or scale 1 and offset 0".into());
    }
    if text.len() > 128 { return Err("Scalar input exceeds 128 bytes".into()); }
    let text = text.trim();
    let range = point.modbus_range()?;
    let raw = if range.area == "coil" && point.data_type == "bool" {
        serde_json::to_string(&[text.parse::<bool>().map_err(|_| "Choose true or false")?])
            .map_err(|_| "Unable to encode the Boolean write")?
    } else {
        if range.area != "holding" { return Err("Typed register writes require a writable holding-register point".into()); }
        macro_rules! integer { ($kind:ty) => { text.parse::<$kind>().map_err(|_| "Invalid integer or value outside the selected type range")?.to_be_bytes().to_vec() }; }
        let bytes = match point.data_type.as_str() {
            "uint16" => integer!(u16), "int16" => integer!(i16),
            "uint32" => integer!(u32), "int32" => integer!(i32),
            "uint64" => integer!(u64), "int64" => integer!(i64),
            "float32" => {
                let value = text.parse::<f32>().map_err(|_| "Invalid float32 value")?;
                if !value.is_finite() { return Err("Float32 must be finite and in range".into()); }
                value.to_be_bytes().to_vec()
            }
            "float64" => {
                let value = text.parse::<f64>().map_err(|_| "Invalid float64 value")?;
                if !value.is_finite() { return Err("Float64 must be finite and in range".into()); }
                value.to_be_bytes().to_vec()
            }
            _ => return Err("Unsupported typed Modbus scalar".into()),
        };
        let mut words = bytes.chunks_exact(2).map(|b| if point.byte_swap {
            u16::from_le_bytes([b[0], b[1]])
        } else { u16::from_be_bytes([b[0], b[1]]) }).collect::<Vec<_>>();
        if point.word_order == "little" { words.reverse(); }
        serde_json::to_string(&words).map_err(|_| "Unable to encode the register write")?
    };
    let mut preview = preview_point_write(point, protocol, &raw, verify)?;
    let decoded = point.decode(protocol, preview.write.value.as_ref().ok_or("Missing preview value")?)?;
    preview.description = format!("Typed {} / entered {text} / decoded {decoded:?} / byte swap {} / word order {}. {}", point.data_type, point.byte_swap, point.word_order, preview.description);
    Ok(preview)
}
