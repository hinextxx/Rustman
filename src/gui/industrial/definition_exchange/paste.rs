use rustman_iot_application::definitions::PointDefinition;

pub(crate) fn decode(text: &str, delimiter: u8) -> Result<Vec<PointDefinition>, String> {
    super::super::spreadsheet::decode(text, delimiter,
        &["device_id", "name", "target", "data_type", "initial_value"], &["enabled", "writable"],
        rustman_iot_api::simulation::MAX_SIMULATION_POINTS, |row, headers, record| {
            let mut point = PointDefinition { id: format!("paste-{row}"), enabled: false, writable: false, ..Default::default() };
            for (name, value) in headers.iter().zip(record.iter()) {
                let invalid = || format!("Row {row}, column '{name}': invalid value '{value}'");
                match name {
                    "device_id" => point.device_id = value.into(),
                    "name" => point.name = value.into(),
                    "target" => point.target = value.into(),
                    "data_type" => point.data_type = value.into(),
                    "initial_value" => point.value = value.into(),
                    "enabled" => point.enabled = value.parse().map_err(|_| invalid())?,
                    "writable" => point.writable = value.parse().map_err(|_| invalid())?,
                    _ => unreachable!("headers validated"),
                }
            }
            Ok(point)
        })
}
