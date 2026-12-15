use super::*;

impl RedisWorkspace {
    pub(in crate::gui::views::app_view::redis) fn render_pubsub(
        &self,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let panel = &self.pubsub;
        let editing = self.saving || self.creating;
        let binding_locked = editing || panel.stop.is_some();
        let publishing = panel.publish_stop.is_some();
        let action = if panel.closing {
            "Closing..."
        } else if panel.client.is_some() {
            "Unsubscribe"
        } else if panel.stop.is_some() {
            "Cancel"
        } else {
            "Subscribe"
        };
        v_flex().flex_1().min_h_0().min_w_0().overflow_hidden().gap(WORKSPACE_GAP)
            .child(h_flex().items_center().flex_wrap().gap(WORKSPACE_GAP).flex_shrink_0()
                .child(tr("Subscribe"))
                .child(ui_layout::fixed_form_control(px(110.)).child(Select::new(&panel.mode_select).with_size(FORM_CONTROL_SIZE).w_full().disabled(binding_locked)))
                .child(div().flex_1().min_w(px(180.)).child(Input::new(&panel.channel).disabled(binding_locked)))
                .child(ui_layout::fixed_form_control(px(80.)).child(Select::new(&panel.channel_select).with_size(FORM_CONTROL_SIZE).w_full().disabled(binding_locked)))
                .child(form_action("redis-subscribe").label(action).disabled(panel.closing || (editing && panel.stop.is_none())).on_click(cx.listener(|this, _, _, cx| this.toggle_subscription(cx)))))
            .child(div().flex_shrink_0().text_xs().text_color(cx.theme().muted_foreground)
                .child(panel.subscription_status.clone())
                .when(!panel.subscription_scope.is_empty(), |area| area.child(div().child(format!("Subscription scope: {}", panel.subscription_scope)))))
            .child(v_flex().flex_1().flex_basis(px(0.)).min_h_0().min_w_0().gap(WORKSPACE_GAP).overflow_hidden()
                .child(h_flex().items_center().flex_wrap().gap(WORKSPACE_GAP).flex_shrink_0()
                    .child(tr("Publish to"))
                    .child(div().flex_1().min_w(px(180.)).child(Input::new(&panel.publish_channel).disabled(editing)))
                    .child(ui_layout::fixed_form_control(px(80.)).child(Select::new(&panel.publish_select).with_size(FORM_CONTROL_SIZE).w_full().disabled(editing)))
                    .child(tr("Payload"))
                    .child(ui_layout::fixed_form_control(px(90.)).child(Select::new(&panel.payload_select).with_size(FORM_CONTROL_SIZE).w_full().disabled(editing)))
                    .child(form_action("redis-publish").primary().label(tr("Publish")).disabled(editing || publishing).on_click(cx.listener(|this, _, _, cx| this.publish(cx))))
                    .when(publishing, |row| row.child(form_action("redis-publish-cancel").label(tr("Cancel")).on_click(cx.listener(|this, _, _, cx| {
                        if let Some(stop) = &this.pubsub.publish_stop {
                            stop.cancel();
                            this.pubsub.publish_status = "Cancelling; waiting for a confirmed or unconfirmed outcome...".into();
                            cx.notify();
                        }
                    })))))
                .child(div().flex_1().min_h_0().min_w_0().overflow_hidden().child(Editor::new(&panel.payload).size_full().disabled(editing)))
                .child(div().flex_shrink_0().text_xs().text_color(cx.theme().muted_foreground)
                    .child(panel.publish_status.clone())
                    .when_some(panel.publish_scope.as_ref(), |area, scope| area.child(div().child(format!(
                        "Executed scope: {} | channel {} | payload {} B", scope.endpoint, operations::scope_preview(&scope.channel), scope.payload_bytes))))))
            .child(self.render_push_inspector(cx))
    }

    fn render_push_inspector(&self, cx: &Context<Self>) -> impl IntoElement {
        let panel = &self.pubsub;
        let index = panel
            .receipts
            .iter()
            .position(|row| Some(row.sequence) == panel.selected);
        let selected = index.and_then(|index| panel.receipts.get(index));
        let previous = index
            .and_then(|index| index.checked_sub(1))
            .and_then(|index| panel.receipts.get(index))
            .map(|row| row.sequence);
        let next = index
            .and_then(|index| panel.receipts.get(index + 1))
            .map(|row| row.sequence);
        let export = selected.map(|row| row.message.payload.clone());
        let body = if let Some(row) = selected {
            let message = &row.message;
            let mut text = format!(
                "Subscription session {} | receipt {}\n\nChannel\n{}\n",
                message.session_id,
                row.sequence,
                response::bytes_preview(&message.channel)
            );
            if let Some(pattern) = &message.pattern {
                text.push_str(&format!(
                    "\nMatched pattern\n{}\n",
                    response::bytes_preview(pattern)
                ));
            }
            text.push_str(&format!(
                "\nPayload\n{}",
                response::bytes_preview(&message.payload)
            ));
            TextView::markdown(
                format!("redis-push-{}-{}", message.session_id, row.sequence),
                markdown_code_block("text", &text),
            )
            .scrollable(true)
            .selectable(true)
            .size_full()
            .min_h_0()
            .into_any_element()
        } else {
            centered_content(
                "redis-no-push",
                v_flex()
                    .items_center()
                    .gap(WORKSPACE_GAP)
                    .child(Icon::new(IconName::Inbox).size(px(32.)))
                    .child(tr("No subscription messages"))
                    .child(tr("Subscribe explicitly. Clear affects this local view only.")),
            )
            .into_any_element()
        };
        v_flex()
            .flex_1()
            .flex_basis(px(0.))
            .min_h_0()
            .min_w_0()
            .overflow_hidden()
            .gap(WORKSPACE_GAP)
            .child(
                h_flex()
                    .items_center()
                    .flex_wrap()
                    .gap(WORKSPACE_GAP)
                    .flex_shrink_0()
                    .child(div().flex_1().child(format!(
                        "Messages {}/{} (max {MAX_REDIS_PUSHES}) - {} evicted",
                        index.map_or(0, |index| index + 1),
                        panel.receipts.len(),
                        panel.evicted
                    )))
                    .child(
                        Button::new("redis-push-previous")
                            .small()
                            .label(tr("Previous"))
                            .disabled(previous.is_none())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if this
                                    .pubsub
                                    .receipts
                                    .iter()
                                    .any(|row| Some(row.sequence) == previous)
                                {
                                    this.pubsub.selected = previous;
                                    cx.notify();
                                }
                            })),
                    )
                    .child(
                        Button::new("redis-push-next")
                            .small()
                            .label(tr("Next"))
                            .disabled(next.is_none())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if this
                                    .pubsub
                                    .receipts
                                    .iter()
                                    .any(|row| Some(row.sequence) == next)
                                {
                                    this.pubsub.selected = next;
                                    cx.notify();
                                }
                            })),
                    )
                    .child(
                        Button::new("redis-push-export")
                            .small()
                            .label(tr("Export payload"))
                            .disabled(export.is_none())
                            .on_click(cx.listener(move |_, _, _, cx| {
                                if let Some(bytes) = &export {
                                    cx.emit(ValueExport(bytes.clone()));
                                }
                            })),
                    )
                    .child(
                        Button::new("redis-push-clear")
                            .small()
                            .label(tr("Clear"))
                            .disabled(panel.receipts.is_empty())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.pubsub.clear_receipts();
                                cx.notify();
                            })),
                    ),
            )
            .child(body)
    }
}
