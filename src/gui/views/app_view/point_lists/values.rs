use super::*;
use rustman_iot_application::acquisition::{
    AcquiredRow, CapturedValue, MAX_CAPTURE_BYTES, ValueCapture,
};

impl PointListsView {
    pub(in crate::gui::views::app_view) fn batch_targets(&self, cx: &App) -> Result<Vec<rustman_iot_application::batch_write::Target>, String> {
        self.exchange_scope(cx)?;
        if self.has_cell_edit(cx) { return Err("Finish the cell edit before batch writing".into()); }
        let list = self.selected.and_then(|i| self.drafts.get(i)).ok_or("Select a point list")?;
        Ok(list.points.iter().filter(|p| self.selected_points.contains(&p.id)).cloned()
            .map(|point| if rustman_iot_application::is_modbus(&self.protocol) { rustman_iot_application::batch_write::Target::Modbus(point) } else { rustman_iot_application::batch_write::Target::PlcWord(point) }).collect())
    }
    pub(in crate::gui::views::app_view) fn begin_batch(&mut self, run: String, cancel: tokio_util::sync::CancellationToken, cx: &mut Context<Self>) {
        self.stop(cx);
        self.writing = true;
        self.run_id = Some(run);
        self.cancel = cancel;
        self.write_target = None;
        self.message = "Sequential batch pending; no automatic read-back. Open the batch report to stop remaining writes.".into();
        self.refresh(cx);
    }
    pub(in crate::gui::views::app_view) fn capture_values(
        &self,
        cx: &App,
    ) -> Result<ValueCapture, String> {
        let list = self
            .selected
            .and_then(|i| self.drafts.get(i))
            .ok_or("Select a point list first")?;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        let query = self.search.read(cx).value().to_string();
        let mut budget = MAX_CAPTURE_BYTES;
        let rows = list
            .points
            .iter()
            .map(|point| {
                let sample = self.samples.get(&point.id);
                Ok(AcquiredRow {
                    id: point.id.clone(),
                    name: point.name.clone(),
                    target: point.target.clone(),
                    unit: Some(point.unit),
                    data_type: point.data_type.clone(),
                    enabled: point.enabled,
                    status: self.sample_status(point, now),
                    value: sample
                        .and_then(|s| s.decoded.as_ref())
                        .map(|v| CapturedValue::capture(v, &mut budget))
                        .transpose()?,
                    raw: sample
                        .and_then(|s| s.raw.as_ref())
                        .map(|v| CapturedValue::capture(v, &mut budget))
                        .transpose()?,
                    received_unix_ms: sample
                        .filter(|s| s.received_ms != 0)
                        .map(|s| s.received_ms.to_string()),
                    source_timestamp: None,
                    server_timestamp: None,
                    selected: self.selected_points.contains(&point.id),
                    visible: point_management::matches_query(point, &query),
                })
            })
            .collect::<Result<Vec<_>, String>>()?;
        ValueCapture::new(
            list.protocol.to_string(),
            list.name.clone(),
            list.id.clone(),
            now.to_string(),
            rows,
        )
    }
}
