//! GPUI Kit read-only inspection and click-time exact-byte export.
use super::*;
use gpui_kit::component::text::TextView;

pub(in crate::gui::views::app_view) struct ResponseExport(pub Vec<u8>);
impl EventEmitter<ResponseExport> for CoapWorkspace {}

impl CoapWorkspace {
    pub(super) fn render_response(&self, cx: &Context<Self>) -> impl IntoElement {
        let response = self.response.as_ref();
        v_flex()
            .flex_1()
            .flex_basis(px(0.))
            .min_h_0()
            .min_w_0()
            .overflow_hidden()
            .child(
                ui_layout::status_strip(cx)
                    .child(div().flex_1().min_w_0().child(self.status.clone()))
                    .when(response.is_some_and(|value| value.limited), |row| {
                        row.child(tr("Preview limited; export full bytes"))
                    })
                    .child(
                        Button::new("coap-export-response")
                            .small()
                            .ghost()
                            .icon(IconName::ArrowDown)
                            .label(tr("Export"))
                            .disabled(response.is_none())
                            .tooltip(tr("Export the exact response bytes retained at click time"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                if let Some(response) = &this.response {
                                    cx.emit(ResponseExport(response.response.payload.clone()));
                                }
                            })),
                    ),
            )
            .child(
                ui_layout::workspace_tabs("coap-response-tabs")
                    .selected_index(self.response_tab)
                    .child(Tab::new().label(tr("Text")))
                    .child(Tab::new().label("Hex"))
                    .child(
                        Tab::new()
                            .label("JSON")
                            .disabled(!response.is_some_and(|r| r.json)),
                    )
                    .child(Tab::new().label(tr("Options (Hex)")))
                    .on_click(cx.listener(|this, ix, _, cx| {
                        if *ix != 2 || this.response.as_ref().is_some_and(|r| r.json) {
                            this.response_tab = *ix;
                            cx.notify();
                        }
                    })),
            )
            .child(match response {
                None => centered_content(
                    "coap-empty",
                    v_flex()
                        .items_center()
                        .gap(WORKSPACE_GAP)
                        .child(Icon::new(IconName::Inbox).size(px(32.)))
                        .child(tr("No CoAP response"))
                        .child(tr("Send a request to a CoAP peer or start Observe.")),
                )
                .into_any_element(),
                Some(response) => TextView::markdown(
                    format!("coap-{}-{}", self.revision, self.response_tab),
                    markdown_code_block(
                        if self.response_tab == 2 && response.json {
                            "json"
                        } else {
                            "text"
                        },
                        response.preview(self.response_tab),
                    ),
                )
                .scrollable(true)
                .selectable(true)
                .size_full()
                .min_h_0()
                .into_any_element(),
            })
    }
}
