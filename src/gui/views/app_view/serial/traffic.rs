use super::*;
use crate::gui::traffic::{export_snapshot, TrafficRow};
use gpui_kit::component::v_virtual_list;
use std::rc::Rc;

fn row(entry: &(String, Vec<u8>)) -> TrafficRow<'_> {
    TrafficRow {
        mqtt_metadata: None,
        time: entry.0.split_whitespace().next().unwrap_or_default(),
        source: entry.0.split_whitespace().nth(1).unwrap_or_default(),
        destination: None,
        message: &entry.0,
        bytes: Some(&entry.1),
        semantics: "serial-stream-fragment",
    }
}

impl SerialWorkspace {
    fn inspect_traffic(&mut self, cx: &mut Context<Self>) {
        match self.filter.query(cx) {
            Ok(query) => cx.emit(TrafficInspect(std::sync::Arc::new(crate::gui::traffic::frozen::FrozenTraffic::capture(self.logs.iter().map(row).filter(|row| query.matches(row)))))),
            Err(error) => self.fail(error, cx),
        }
    }
    fn export_traffic(&mut self, cx: &mut Context<Self>) {
        let result = self.filter.query(cx).and_then(|query| {
            export_snapshot(
                "serial",
                self.logs.iter().map(row).filter(|row| query.matches(row)),
            )
        });
        match result {
            Ok(bytes) => cx.emit(TrafficExport {
                bytes,
                filename: format!(
                    "serial-traffic-{}.json",
                    chrono::Local::now().format("%Y%m%d-%H%M%S")
                ),
            }),
            Err(error) => self.fail(error, cx),
        }
    }

    pub(super) fn render_traffic(&self, cx: &Context<Self>) -> impl IntoElement {
        let query = self.filter.query(cx);
        let indices: Vec<_> = self
            .logs
            .iter()
            .enumerate()
            .filter_map(|(index, entry)| {
                query
                    .as_ref()
                    .is_ok_and(|query| query.matches(&row(entry)))
                    .then_some(index)
            })
            .collect();
        let count = indices.len();
        v_flex().flex_1().min_h_0().min_w_0().overflow_hidden()
            .child(h_flex().items_center().gap_2().flex_shrink_0()
                .child(div().flex_1().child(tr("Traffic")))
                .child(form_action("serial-follow").label(tr("Follow")).selected(self.follow)
                    .tooltip(tr("Follow scrolls only; reception continues when disabled."))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.follow = !this.follow;
                        if this.follow { this.log_scroll.scroll_to_bottom(); }
                        cx.notify();
                    })))
                .child(form_action("serial-clear").label(tr("Clear"))
                    .on_click(cx.listener(|this, _, _, cx| { this.logs.clear(); cx.notify(); }))))
            .child(self.filter.toolbar((count, self.logs.len()), false, cx, |this, _, _, cx| this.export_traffic(cx), Some(Box::new(|this, _, _, cx| this.inspect_traffic(cx)))))
            .child(if count == 0 {
                centered_content("serial-empty", v_flex().items_center().gap(WORKSPACE_GAP)
                    .child(Icon::new(IconName::Inbox).size(px(32.)))
                    .child(if self.logs.is_empty() { "No serial traffic" } else { "No matching traffic" }))
                    .into_any_element()
            } else {
                v_flex().flex_1().min_h_0().w_full().overflow_hidden()
                    .child(v_virtual_list(cx.entity(), "serial-traffic", Rc::new(vec![gpui_kit::size(px(0.), px(80.)); count]),
                        move |this, range, _, cx| range.map(|index| {
                            let Some((title, bytes)) = this.logs.get(indices[index]) else { return div().into_any_element(); };
                            let preview = this.encoding(cx).display(&bytes[..bytes.len().min(512)]);
                            let copy = bytes.clone();
                            let download = bytes.clone();
                            let encoding = this.encoding(cx);
                            v_flex().h(px(80.)).w_full().min_w_0().overflow_hidden().p_2()
                                .child(h_flex().gap_2().items_center()
                                    .child(div().flex_1().text_xs().child(title.clone()))
                                    .child(Button::new(("serial-copy", indices[index])).ghost().icon(IconName::Copy).accessibility_label(tr("Copy serial entry"))
                                        .tooltip(tr("Copy this entry in the selected display encoding"))
                                        .on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(encoding.display(&copy)))))
                                    .child(Button::new(("serial-download", indices[index])).ghost().icon(IconName::ArrowDown).accessibility_label(tr("Download serial bytes"))
                                        .tooltip(tr("Download original bytes"))
                                        .on_click(cx.listener(move |_, _, _, cx| cx.emit(TrafficExport {
                                            bytes: download.clone(), filename: "serial-entry.bin".into(),
                                        })))))
                                .child(div().text_sm().overflow_hidden().child(preview))
                                .into_any_element()
                        }).collect()).track_scroll(&self.log_scroll))
                    .vertical_scrollbar(&self.log_scroll).into_any_element()
            })
    }
}
