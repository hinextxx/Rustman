//! Spreadsheet definition decoding. Device values and endpoints are never admitted.
use rustman_iot_application::{MAX_POINTS, Point, point_exchange::ClientPointDefinition};

const REQUIRED: &[&str] = &["name", "target", "data_type"];
const OPTIONAL: &[&str] = &[
    "enabled",
    "count",
    "unit",
    "address_base",
    "byte_swap",
    "word_order",
    "scale",
    "offset",
];

pub(crate) fn decode(text: &str, delimiter: u8) -> Result<Vec<ClientPointDefinition>, String> {
    super::super::spreadsheet::decode(text, delimiter, REQUIRED, OPTIONAL, MAX_POINTS, |row, headers, record| {
        let mut point = ClientPointDefinition::from(&Point {
            enabled: false,
            ..Default::default()
        });
        for (name, value) in headers.iter().zip(record.iter()) {
            let invalid = || format!("Row {row}, column '{name}': invalid value '{value}'");
            match name {
                "name" => point.name = value.into(),
                "target" => point.target = value.into(),
                "data_type" => point.data_type = value.into(),
                "enabled" => point.enabled = value.parse().map_err(|_| invalid())?,
                "count" => point.count = value.parse().map_err(|_| invalid())?,
                "unit" => point.unit = value.parse().map_err(|_| invalid())?,
                "address_base" => point.address_base = value.parse().map_err(|_| invalid())?,
                "byte_swap" => point.byte_swap = value.parse().map_err(|_| invalid())?,
                "word_order" => point.word_order = value.into(),
                "scale" => point.scale = value.into(),
                "offset" => point.offset = value.into(),
                _ => unreachable!("headers validated before reading records"),
            }
        }
        Ok(point)
    })
}
