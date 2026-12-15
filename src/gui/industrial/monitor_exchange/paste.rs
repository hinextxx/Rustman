use super::MonitorNode;

pub(crate) fn decode(text: &str, delimiter: u8) -> Result<Vec<MonitorNode>, String> {
    super::super::spreadsheet::decode(text, delimiter, &["node_id"], &["enabled"], 64, |row, headers, record| {
        let mut node = MonitorNode { node_id: String::new(), enabled: false };
        for (name, value) in headers.iter().zip(record.iter()) {
            match name {
                "node_id" => node.node_id = value.trim().into(),
                "enabled" => node.enabled = value.parse().map_err(|_| format!("Row {row}, column 'enabled': expected true or false"))?,
                _ => unreachable!("headers validated"),
            }
        }
        Ok(node)
    })
}
