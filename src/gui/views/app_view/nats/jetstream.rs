//! Existing-resource authoring and local receipt inspection; no implicit broker operations.
use super::*;
use rustman_application::{
    domain::request::NatsJetStreamDefinition,
    protocol::nats::{MAX_NATS_MESSAGES, NatsDelivery, NatsDeliveryHandle},
};
use std::collections::VecDeque;

struct Receipt {
    delivery: NatsDelivery,
    status: &'static str,
}

pub(super) struct JetStreamPanel {
    saved_selection: bool,
    stream: Entity<InputState>,
    consumer: Entity<InputState>,
    message_id: Entity<InputState>,
    count: Entity<SelectState<SearchableVec<&'static str>>>,
    count_value: u8,
    receipts: VecDeque<Receipt>,
    selected: usize,
    revision: u64,
    evicted: u64,
}

impl JetStreamPanel {
    pub(super) fn new(window: &mut Window, cx: &mut Context<NatsWorkspace>) -> Self {
        let count = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(vec!["1", "2", "3", "4"]),
                Some(IndexPath::default()),
                window,
                cx,
            )
        });
        cx.subscribe_in(
            &count,
            window,
            |this, _, event: &SelectEvent<SearchableVec<&'static str>>, _, cx| {
                let SelectEvent::Confirm(value) = event;
                if let Some(count) = value.and_then(|value| value.parse::<u8>().ok()) {
                    this.jetstream.count_value = count;
                    cx.notify();
                }
            },
        )
        .detach();
        Self {
            saved_selection: false,
            stream: NatsWorkspace::input("", "Existing stream", window, cx),
            consumer: NatsWorkspace::input("", "Existing pull consumer", window, cx),
            message_id: NatsWorkspace::input("", "Optional message ID", window, cx),
            count,
            count_value: 1,
            receipts: VecDeque::new(),
            selected: 0,
            revision: 0,
            evicted: 0,
        }
    }

    pub(super) fn capture(&self, cx: &App) -> Option<NatsJetStreamDefinition> {
        let draft = NatsJetStreamDefinition {
            stream: self.stream.read(cx).value().to_string(),
            consumer: self.consumer.read(cx).value().to_string(),
            message_id: self.message_id.read(cx).value().to_string(),
            max_messages: self.count_value,
        };
        (self.saved_selection || draft != NatsJetStreamDefinition::default()).then_some(draft)
    }

    pub(super) fn hydrate(
        &mut self,
        draft: Option<NatsJetStreamDefinition>,
        window: &mut Window,
        cx: &mut Context<NatsWorkspace>,
    ) {
        self.saved_selection = draft.is_some();
        let draft = draft.unwrap_or_default();
        for (input, value) in [
            (&self.stream, draft.stream),
            (&self.consumer, draft.consumer),
            (&self.message_id, draft.message_id),
        ] {
            input.update(cx, |state, cx| state.set_value(value, window, cx));
        }
        self.count_value = draft.max_messages;
        let label = match draft.max_messages {
            2 => "2",
            3 => "3",
            4 => "4",
            _ => "1",
        };
        self.count
            .update(cx, |state, cx| state.set_selected_value(&label, window, cx));
        self.clear_receipts();
    }

    pub(super) fn clear_receipts(&mut self) {
        self.receipts.clear();
        self.selected = 0;
        self.evicted = 0;
        self.revision = self.revision.wrapping_add(1);
    }

    pub(super) fn disconnect_receipts(&mut self) {
        for row in &mut self.receipts {
            if row.status == "Awaiting explicit ACK" {
                row.status = "Disconnected - ACK unavailable";
            }
        }
        self.revision = self.revision.wrapping_add(1);
    }

    pub(super) fn receive(&mut self, deliveries: Vec<NatsDelivery>) {
        for delivery in deliveries {
            for row in &mut self.receipts {
                if row.delivery.stream == delivery.stream
                    && row.delivery.consumer == delivery.consumer
                    && row.delivery.stream_sequence == delivery.stream_sequence
                    && row.status == "Awaiting explicit ACK"
                {
                    row.status = "Superseded by redelivery";
                }
            }
            if self.receipts.len() == MAX_NATS_MESSAGES {
                self.receipts.pop_front();
                self.evicted = self.evicted.saturating_add(1);
            }
            self.receipts.push_back(Receipt {
                delivery,
                status: "Awaiting explicit ACK",
            });
        }
        self.selected = self.receipts.len().saturating_sub(1);
        self.revision = self.revision.wrapping_add(1);
    }

    fn mark(&mut self, handle: &NatsDeliveryHandle, status: &'static str) {
        for row in &mut self.receipts {
            if row.delivery.handle == *handle {
                row.status = status;
            }
        }
        self.revision = self.revision.wrapping_add(1);
    }
    pub(super) fn confirm(&mut self, handle: &NatsDeliveryHandle) {
        self.mark(handle, "ACK confirmed");
    }
    pub(super) fn unavailable(&mut self, handle: &NatsDeliveryHandle) {
        self.mark(handle, "ACK unavailable - expired or superseded");
    }
}

impl NatsWorkspace {
    pub(super) fn jetstream_operation(&mut self, publish: bool, cx: &mut Context<Self>) {
        let command = self.capture(cx).and_then(|draft| {
            if publish {
                policy::prepare_jetstream_publish(&draft, &self.context)
            } else {
                policy::prepare_jetstream_fetch(&draft, &self.context)
            }
        });
        match command {
            Ok(command) => self.execute(command, cx),
            Err(error) => {
                self.status = error;
                cx.notify();
            }
        }
    }

    pub(super) fn render_jetstream_editor(
        &self,
        disabled: bool,
        editing: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        v_flex().flex_1().min_h_0().min_w_0().gap(WORKSPACE_GAP)
            .child(h_flex().flex_wrap().items_center().gap(WORKSPACE_GAP).flex_shrink_0()
                .child(div().flex_1().min_w(px(150.)).child(Input::new(&self.jetstream.stream).disabled(editing)))
                .child(div().flex_1().min_w(px(150.)).child(Input::new(&self.jetstream.consumer).disabled(editing)))
                .child(tr("Batch"))
                .child(ui_layout::fixed_form_control(px(66.)).child(Select::new(&self.jetstream.count).with_size(FORM_CONTROL_SIZE).w_full().disabled(editing)))
                .child(form_action("nats-js-fetch").label(tr("Fetch")).disabled(disabled).tooltip("Fetch 1-4 messages from an existing explicit-ACK pull consumer; no automatic ACK").on_click(cx.listener(|this, _, _, cx| this.jetstream_operation(false, cx)))))
            .child(h_flex().flex_wrap().items_center().gap(WORKSPACE_GAP).flex_shrink_0()
                .child(div().flex_1().min_w(px(150.)).child(Input::new(&self.subject).disabled(editing)))
                .child(div().flex_1().min_w(px(150.)).child(Input::new(&self.jetstream.message_id).disabled(editing)))
                .child(ui_layout::fixed_form_control(px(88.)).child(Select::new(&self.encoding).with_size(FORM_CONTROL_SIZE).w_full().disabled(editing)))
                .child(form_action("nats-js-publish").label(tr("Publish with ACK")).disabled(disabled).tooltip("Publish to the named stream using the shared Message draft and Headers; no hidden retry").on_click(cx.listener(|this, _, _, cx| this.jetstream_operation(true, cx)))))
            .child(div().text_xs().text_color(cx.theme().muted_foreground).flex_shrink_0().child("Existing resources only. Payload and Headers are shared with Message. ACKs can expire; nothing is provisioned."))
            .child(div().flex_1().min_h_0().overflow_hidden().child(Editor::new(&self.payload).size_full().disabled(editing)))
    }

    pub(super) fn render_jetstream_receipts(
        &self,
        disabled: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let panel = &self.jetstream;
        let selected = panel.receipts.get(panel.selected);
        let ack_handle = selected
            .filter(|row| row.status == "Awaiting explicit ACK")
            .map(|row| row.delivery.handle.clone());
        v_flex().flex_1().flex_basis(px(0.)).min_w_0().min_h_0().overflow_hidden()
            .child(h_flex().items_center().flex_wrap().gap(WORKSPACE_GAP).flex_shrink_0()
                .child(div().flex_1().child(format!("JetStream {}/{} - {} evicted", if selected.is_some() { panel.selected + 1 } else { 0 }, panel.receipts.len(), panel.evicted)))
                .child(Button::new("nats-js-previous").small().label(tr("Previous")).disabled(panel.selected == 0).on_click(cx.listener(|this, _, _, cx| { this.jetstream.selected = this.jetstream.selected.saturating_sub(1); cx.notify(); })))
                .child(Button::new("nats-js-next").small().label(tr("Next")).disabled(panel.selected + 1 >= panel.receipts.len()).on_click(cx.listener(|this, _, _, cx| { this.jetstream.selected += 1; cx.notify(); })))
                .child(Button::new("nats-js-ack").small().label(tr("ACK selected")).disabled(disabled || ack_handle.is_none()).tooltip("Explicitly acknowledge this exact delivery; this changes the external consumer state").on_click(cx.listener(move |this, _, _, cx| { if let Some(delivery) = ack_handle.clone() { this.execute(NatsCommand::JetStreamAck { delivery }, cx); } })))
                .child(Button::new("nats-js-export").small().label(tr("Export payload")).disabled(selected.is_none()).on_click(cx.listener(|this, _, _, cx| { if let Some(row) = this.jetstream.receipts.get(this.jetstream.selected) { cx.emit(PayloadExport(row.delivery.message.payload.clone())); } })))
                .child(Button::new("nats-js-clear").small().label(tr("Clear")).disabled(panel.receipts.is_empty() || self.command_pending).on_click(cx.listener(|this, _, _, cx| { this.jetstream.clear_receipts(); this.status = "Local receipts cleared; no ACK sent. Unacknowledged deliveries can return after expiry.".into(); cx.notify(); }))))
            .child(if let Some(row) = selected {
                let delivery = &row.delivery;
                let preview = format!("Stream: {}\nConsumer: {}\nStream sequence: {}\nConsumer sequence: {}\nDelivery count: {}\nPending at receipt: {}\n{}\n\n{}", delivery.stream, delivery.consumer, delivery.stream_sequence, delivery.consumer_sequence, delivery.delivery_count, delivery.pending, row.status, message_preview(&delivery.message));
                TextView::markdown(format!("nats-js-receipt-{}-{}", panel.revision, panel.selected), markdown_code_block("text", &preview)).scrollable(true).selectable(true).size_full().min_h_0().into_any_element()
            } else {
                centered_content("nats-js-no-receipts", v_flex().items_center().gap(WORKSPACE_GAP).child(Icon::new(IconName::Inbox).size(px(32.))).child(tr("No JetStream deliveries")).child(tr("Fetch from an existing consumer. ACK is always explicit."))).into_any_element()
            })
    }
}
