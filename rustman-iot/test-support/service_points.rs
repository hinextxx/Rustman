// Test-only loopback fixture construction; not a product import API.
use rustman_iot_api::{DataValue, ProtocolId, SimulatorDataPoint};
use rustman_iot_application::{Point, PointList, supports_point_lists, validate_point_lists, MAX_POINTS};

#[derive(Debug)]
pub struct ServicePointPreview {
    pub list: PointList,
    pub skipped: Vec<String>,
}

/// # Errors
/// Rejects unsupported pollers, empty results, oversized lists or invalid identities.
pub fn client_list_from_service(protocol: ProtocolId, id: String, name: String, points: &[SimulatorDataPoint]) -> Result<ServicePointPreview, String> {
    if !supports_point_lists(&protocol) {
        return Err("This protocol uses its dedicated read/subscription workspace; generic client point lists are not qualified".into());
    }
    let mut preview = ServicePointPreview { list: PointList { id, name, protocol, interval_ms: 1000, points: vec![] }, skipped: vec![] };
    for definition in points.iter().filter(|p| p.enabled) {
        match convert(&preview.list.protocol, definition) {
            Ok(mut point) => {
                point.id = format!("{}-{}", preview.list.id, preview.list.points.len() + 1);
                preview.list.points.push(point);
            }
            Err(error) => preview.skipped.push(format!("{}: {error}", definition.name)),
        }
    }
    if preview.list.points.is_empty() { return Err(format!("No qualified readable points. {}", preview.skipped.join("; "))); }
    if preview.list.points.len() > MAX_POINTS { return Err(format!("Client lists support {MAX_POINTS} points; select a smaller scope")); }
    validate_point_lists(std::slice::from_ref(&preview.list))?;
    Ok(preview)
}

fn convert(protocol: &ProtocolId, definition: &SimulatorDataPoint) -> Result<Point, String> {
    if matches!(definition.value, DataValue::List(_) | DataValue::Bytes(_) | DataValue::Object(_)) {
        return Err("Array/structure/byte-count mapping needs explicit client configuration".into());
    }
    let mut point = Point { name: definition.name.clone(), target: definition.target.clone(),
        data_type: definition.data_type.clone(), ..Point::default() };
    if rustman_iot_application::is_modbus(protocol) {
        point.unit = match definition.options.get("unit_id") {
            Some(DataValue::Unsigned(unit)) => u8::try_from(*unit).map_err(|_| "Unit must fit one byte")?,
            _ => definition.device_id.parse::<u8>().map_err(|_| "An explicit Modbus unit is required")?,
        };
        if point.unit == 0 { return Err("Broadcast points cannot be read".into()); }
        if let Some(value) = definition.options.get("word_order") {
            let DataValue::Text(order) = value else { return Err("Invalid word order".into()); };
            point.word_order.clone_from(order);
        }
        if let Some(value) = definition.options.get("byte_swap") {
            let DataValue::Boolean(swap) = value else { return Err("Invalid byte swap".into()); };
            point.byte_swap = *swap;
        }
    } else if *protocol == ProtocolId::OmronFins {
        let order = match definition.options.get("word_order") {
            None => "ABCD",
            Some(DataValue::Text(order)) => order.as_str(),
            _ => return Err("Invalid FINS word order".into()),
        };
        let (words, swap) = match order {
            "ABCD" => ("big", false), "BADC" => ("big", true),
            "CDAB" => ("little", false), "DCBA" => ("little", true),
            _ => return Err("Unknown FINS word order".into()),
        };
        point.word_order = words.into(); point.byte_swap = swap;
    }
    point.read_request(protocol)?;
    Ok(point)
}
