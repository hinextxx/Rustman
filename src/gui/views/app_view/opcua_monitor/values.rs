use super::*;
use rustman_iot_api::ProtocolId;
use rustman_iot_application::acquisition::{
    AcquiredRow, CapturedValue, ValueCapture, MAX_CAPTURE_BYTES,
};

impl OpcUaMonitorView {
    pub(in crate::gui::views::app_view) fn batch_targets(&self, cx: &App) -> Result<Vec<rustman_iot_application::batch_write::Target>, String> {
        self.exchange_scope(cx)?;
        let draft = self.current().ok_or("Select a monitoring group")?;
        draft.config.nodes.iter().filter(|n| self.selected_nodes.contains(*n)).map(|node| {
            if draft.disabled.contains(node) { return Err("Disabled nodes cannot be batch-written".into()); }
            Ok(rustman_iot_application::batch_write::Target::OpcUa { node: super::inline::node_id_key(node)?, data_type: String::new() })
        }).collect()
    }
    pub(in crate::gui::views::app_view) fn begin_batch(&mut self, cx: &mut Context<Self>) {
        self.busy = true;
        self.fresh.clear();
        self.snapshots.clear();
        self.message = "Sequential batch pending; open the batch report to stop remaining writes.".into();
        self.refresh(cx);
    }
    pub(in crate::gui::views::app_view) fn capture_values(
        &self,
        cx: &App,
    ) -> Result<ValueCapture, String> {
        self.ensure_cell_finished()?;
        if self.browsing {
            return Err("Return to monitored values before exporting".into());
        }
        let draft = self.current().ok_or("Select a monitoring group first")?;
        let query = self.search.read(cx).value().to_lowercase();
        let mut budget = MAX_CAPTURE_BYTES;
        let rows = draft
            .config
            .nodes
            .iter()
            .map(|node| {
                let sample = self.samples.get(&(draft.config.name.clone(), node.clone()));
                let value = |key| sample.and_then(|s| s.get(key));
                let timestamp = |key| {
                    value(key)
                        .filter(|v| !matches!(v, DataValue::Null))
                        .map(|v| text_value(Some(v)))
                };
                Ok(AcquiredRow {
                    id: node.clone(),
                    name: node.clone(),
                    target: node.clone(),
                    unit: None,
                    data_type: text_value(value("data_type")),
                    enabled: !draft.disabled.contains(node),
                    status: self.sample_status(draft, node),
                    value: value("value")
                        .map(|v| CapturedValue::capture(v, &mut budget))
                        .transpose()?,
                    raw: None,
                    received_unix_ms: timestamp("received_unix_ms"),
                    source_timestamp: timestamp("source_timestamp"),
                    server_timestamp: timestamp("server_timestamp"),
                    selected: self.selected_nodes.contains(node),
                    visible: node.to_lowercase().contains(&query),
                })
            })
            .collect::<Result<Vec<_>, String>>()?;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        ValueCapture::new(
            ProtocolId::OpcUa.to_string(),
            draft.config.name.clone(),
            draft.config.name.clone(),
            now.to_string(),
            rows,
        )
    }
}
