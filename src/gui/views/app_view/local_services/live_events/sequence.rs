use super::*;
use rustman_application::simulators::event_sequence::{EventSequence, EventStep, SequenceProgress};
use tokio_util::sync::CancellationToken;

pub(super) struct SequenceState {
    draft: EventSequence,
    delay: Entity<InputState>,
    pub(super) cancellation: Option<CancellationToken>,
    progress: SequenceProgress,
}
impl SequenceState {
    pub(super) fn new(window: &mut Window, cx: &mut Context<EventComposer>) -> Self {
        Self {
            draft: EventSequence::default(),
            delay: cx.new(|cx| {
                InputState::new(window, cx)
                    .default_value("1000")
                    .localized_placeholder("Delay before step (ms)", window, cx)
            }),
            cancellation: None,
            progress: SequenceProgress::default(),
        }
    }
    pub(super) fn stop(&self) {
        if let Some(token) = &self.cancellation {
            token.cancel();
        }
    }
}
impl Drop for SequenceState {
    fn drop(&mut self) {
        self.stop();
    }
}
impl EventComposer {
    fn append_step(&mut self, cx: &mut Context<Self>) {
        if self.pending || self.loading || !self.valid(cx) {
            return;
        }
        let result = (|| {
            let delay_ms = self
                .sequence
                .delay
                .read(cx)
                .value()
                .parse::<u64>()
                .map_err(|_| "Delay must be an unsigned millisecond count".to_owned())?;
            let mut draft = self.sequence.draft.clone();
            draft.steps.push(EventStep {
                delay_ms,
                event: self.current_event(cx)?,
            });
            draft
                .validate(self.kind)
                .map_err(|error| error.user_message())?;
            Ok::<_, String>(draft)
        })();
        match result {
            Ok(draft) => {
                self.sequence.draft = draft;
                self.status =
                    "Current message captured as a finite step; nothing sent or saved.".into();
            }
            Err(error) => self.status = error,
        }
        cx.notify();
    }
    fn start_sequence(&mut self, cx: &mut Context<Self>) {
        if self.pending || self.loading || self.peers_pending || !self.valid(cx) {
            return;
        }
        if let Err(error) = self.sequence.draft.validate(self.kind) {
            self.status = error.user_message();
            cx.notify();
            return;
        }
        let target = match self.selected_target() {
            Ok(target) => target,
            Err(error) => {
                self.status = error;
                cx.notify();
                return;
            }
        };
        let cancellation = CancellationToken::new();
        self.sequence.cancellation = Some(cancellation.clone());
        self.sequence.progress = SequenceProgress {
            total_steps: self.sequence.draft.steps.len(),
            ..Default::default()
        };
        let (tx, mut updates) = tokio::sync::watch::channel(self.sequence.progress.clone());
        let controller = self.controller.clone();
        let id = self.id.clone();
        let kind = self.kind;
        let draft = self.sequence.draft.clone();
        self.pending = true;
        self.generation = self.generation.wrapping_add(1);
        self.status = "Capturing current recipients, then queuing a finite sequence once...".into();
        let mut job = tokio::spawn(async move {
            controller
                .run_event_sequence(id, kind, draft, target, cancellation, tx)
                .await
        });
        cx.spawn(async move |this, cx| {
            let mut open = true;
            let result = loop {
                tokio::select! {
                    result = &mut job => break result,
                    changed = updates.changed(), if open => {
                        if changed.is_err() { open = false; continue; }
                        let progress = updates.borrow_and_update().clone();
                        let _ = this.update(cx, |this, cx| {
                            this.sequence.progress = progress;
                            if !this.valid(cx) { this.sequence.stop(); }
                            cx.notify();
                        });
                    }
                }
            };
            let _ = this.update(cx, |this, cx| {
                this.pending = false;
                this.sequence.cancellation = None;
                this.status = match result {
                    Ok(Ok(report)) => { this.sequence.progress = report.progress.clone(); report.summary() }
                    Ok(Err(error)) => error.user_message(),
                    Err(_) => "Sequence task interrupted; last admission unknown. Nothing is automatically retried.".into(),
                };
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
    pub(super) fn render_sequence(&self, cx: &Context<Self>) -> impl IntoElement {
        let disabled = self.pending || self.loading || !self.valid(cx);
        v_flex().gap_1()
            .child(Label::new(tr("Finite sequence (session only)")).text_sm())
            .child(h_flex().gap_1().items_center().flex_wrap()
                .child(Label::new(tr("Delay before step (ms)")).text_xs())
                .child(div().w(px(100.)).child(Input::new(&self.sequence.delay).disabled(disabled)))
                .child(Button::new("service-sequence-append").small().label(tr("Append current"))
                    .disabled(disabled || self.sequence.draft.steps.len() >= 16)
                    .on_click(cx.listener(|this, _, _, cx| this.append_step(cx))))
                .child(Button::new("service-sequence-clear").small().label(tr("Clear steps"))
                    .disabled(disabled || self.sequence.draft.steps.is_empty())
                    .on_click(cx.listener(|this, _, _, cx| { this.sequence.draft.steps.clear(); this.status = "Unsent sequence cleared; presets and editor unchanged.".into(); cx.notify(); }))))
            .child(Label::new("At most 16 captured steps / 60 seconds of delay. Current peers are captured at Start; new peers do not join. No replay, retry or delivery ACK. Closing this dialog cancels remaining steps.").text_xs().whitespace_normal())
            .children(self.sequence.draft.steps.iter().enumerate().map(|(index, step)| {
                h_flex().gap_1().items_center()
                    .child(Label::new(format!("{}. Delay {} ms; captured {} event", index + 1, step.delay_ms, self.kind.label())).text_xs())
                    .child(Button::new(("service-sequence-remove", index)).xsmall().ghost().icon(IconName::Close)
                        .tooltip(format!("Remove step {}", index + 1)).disabled(disabled)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if !this.pending && index < this.sequence.draft.steps.len() { this.sequence.draft.steps.remove(index); cx.notify(); }
                        })))
            }))
    }
    pub(super) fn sequence_actions(&self, cx: &Context<Self>) -> impl IntoElement {
        let active = self.sequence.cancellation.is_some();
        h_flex().gap_2().items_center().flex_wrap().flex_shrink_0()
            .child(Button::new("service-sequence-start").label(format!("Start {} steps", self.sequence.draft.steps.len()))
                .disabled(self.pending || self.loading || self.peers_pending || !self.valid(cx) || self.sequence.draft.steps.is_empty())
                .on_click(cx.listener(|this, _, _, cx| this.start_sequence(cx))))
            .child(Button::new("service-sequence-stop").label(tr("Stop sequence")).disabled(!active)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.sequence.stop(); this.status = "Stopping remaining steps. An in-flight queue admission may already have happened; no retry.".into(); cx.notify();
                })))
            .when(active, |row| row.child(Label::new(format!("Queued {}/{} for {} peers", self.sequence.progress.queued_steps, self.sequence.progress.total_steps, self.sequence.progress.receivers)).text_xs()))
    }
}
