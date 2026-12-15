use super::*;
use gpui_kit::component::WindowExt as _;

impl OpcUaMonitorView {
    pub(super) fn inspect_sample(
        &mut self,
        node: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let result = (|| -> Result<String, String> {
            let group = &self
                .current()
                .ok_or("Select a monitoring group")?
                .config
                .name;
            let sample = self
                .samples
                .get(&(group.clone(), node.into()))
                .ok_or("No retained sample for this node")?;
            let captured = rustman_iot_application::acquisition::CapturedValue::capture(
                &DataValue::Object(sample.clone()),
                &mut (1024 * 1024),
            )?;
            let json = serde_json::to_string_pretty(&captured).map_err(|e| e.to_string())?;
            Ok(format!(
                "Group: {group}\nNode: {node}\nSession generation: {:?}\nState: {}\n\nFrozen retained sample; no read, write or refresh. Numbers are exact typed strings; bytes are byte arrays. Unsupported bodies are not decoded.\n\n{json}",
                self.generation,
                self.sample_status(self.current().unwrap(), &node.to_owned())
            ))
        })();
        let details = match result {
            Ok(v) => v,
            Err(e) => {
                self.failure(&e, cx);
                return;
            }
        };
        let text: SharedString = markdown_code_block("text", &details).into();
        let handle = window.window_handle();
        cx.defer(move |cx| {
            let _ = cx.update_window(handle, move |_, window, cx| {
                let id = ElementId::Name(format!("opcua-value-{}", uuid::Uuid::new_v4()).into());
                window.open_dialog(cx, move |dialog, window, _| {
                    let layout = ui_layout::DialogLayout::new(window.viewport_size(), px(760.));
                    layout.frame(dialog).title(tr("Frozen OPC UA value")).child(
                        layout.pane(px(420.)).child(
                            gpui_kit::component::text::TextView::markdown(id.clone(), text.clone())
                                .scrollable(true)
                                .selectable(true),
                        ),
                    )
                });
            });
        });
    }
}
