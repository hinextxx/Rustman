use super::*;

impl RedisWorkspace {
    pub(in crate::gui::views::app_view::redis) fn render_write(
        &self,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let panel = &self.write;
        let editing = self.saving || self.creating || panel.reviewing;
        v_flex()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .gap(WORKSPACE_GAP)
            .child(
                h_flex()
                    .items_center()
                    .flex_wrap()
                    .flex_shrink_0()
                    .gap(WORKSPACE_GAP)
                    .child(tr("Key"))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(180.))
                            .child(Input::new(&panel.key).disabled(editing)),
                    )
                    .child(
                        ui_layout::fixed_form_control(px(80.)).child(
                            Select::new(&panel.key_select)
                                .with_size(FORM_CONTROL_SIZE)
                                .w_full()
                                .disabled(editing),
                        ),
                    )
                    .child(tr("Value"))
                    .child(
                        ui_layout::fixed_form_control(px(90.)).child(
                            Select::new(&panel.value_select)
                                .with_size(FORM_CONTROL_SIZE)
                                .w_full()
                                .disabled(editing),
                        ),
                    )
                    .child(
                        form_action("redis-write-review")
                            .primary()
                            .label(tr("Review SET"))
                            .disabled(editing || panel.pending())
                            .on_click(
                                cx.listener(|this, _, window, cx| this.review_write(window, cx)),
                            ),
                    )
                    .when(panel.pending(), |row| {
                        row.child(form_action("redis-write-cancel").label(tr("Cancel")).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.write.stop();
                                cx.notify();
                            }),
                        ))
                    }),
            )
            .child(
                h_flex()
                    .items_center()
                    .flex_wrap()
                    .flex_shrink_0()
                    .gap(WORKSPACE_GAP)
                    .child(tr("Condition"))
                    .child(
                        ui_layout::fixed_form_control(px(190.)).child(
                            Select::new(&panel.condition_select)
                                .with_size(FORM_CONTROL_SIZE)
                                .w_full()
                                .disabled(editing),
                        ),
                    )
                    .child("TTL")
                    .child(
                        ui_layout::fixed_form_control(px(180.)).child(
                            Select::new(&panel.expiry_select)
                                .with_size(FORM_CONTROL_SIZE)
                                .w_full()
                                .disabled(editing),
                        ),
                    )
                    .when(panel.expiry == RedisWriteExpiry::AfterMillis, |row| {
                        row.child(
                            div()
                                .w(px(120.))
                                .child(Input::new(&panel.expiry_ms).disabled(editing)),
                        )
                        .child("ms")
                    }),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .flex_shrink_0()
                    .child(
                        "SET can replace any value type. No deletion, retry or automatic readback.",
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .overflow_hidden()
                    .child(Editor::new(&panel.value).size_full().disabled(editing)),
            )
            .child(ui_layout::status_strip(cx).child(panel.status.clone()))
            .when_some(panel.scope.as_ref(), |view, scope| {
                view.child(
                    div()
                        .h(px(135.))
                        .min_h_0()
                        .flex_shrink_0()
                        .overflow_hidden()
                        .child(
                            TextView::markdown(
                                format!("redis-write-scope-{}", panel.generation),
                                markdown_code_block(
                                    "text",
                                    &format!(
                                        "Submitted SET scope (not the current editor)\n{}",
                                        scope_text(scope)
                                    ),
                                ),
                            )
                            .selectable(true)
                            .scrollable(true)
                            .size_full(),
                        ),
                )
            })
    }
}
