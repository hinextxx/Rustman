use super::*;
use gpui_kit::component::{WindowExt, dialog::DialogButtonProps};
use std::{cell::RefCell, rc::Rc};

impl RedisWorkspace {
    pub(in crate::gui::views::app_view) fn review_write(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.tab != 2
            || self.saving
            || self.creating
            || self.pending.is_some()
            || self.write.busy()
        {
            return;
        }
        let input = match self.capture(cx) {
            Ok(input) => input,
            Err(error) => {
                self.write.status = error;
                cx.notify();
                return;
            }
        };
        let mut effective = input.clone();
        effective.write.get_or_insert_with(Default::default);
        let review = match self.service.writes.review(&effective, &self.context) {
            Ok(review) => review,
            Err(error) => {
                self.write.status = error;
                cx.notify();
                return;
            }
        };
        let scope = review.scope();
        let bytes = review.value().to_vec();
        let preview = markdown_code_block(
            "text",
            &format!(
                "{}\n\nNew value\n{}",
                scope_text(&scope),
                response::bytes_preview(&bytes)
            ),
        );
        let review = Rc::new(RefCell::new(Some(review)));
        let generation = uuid::Uuid::new_v4();
        self.write.generation = generation;
        self.write.reviewing = true;
        self.write.status = "Review open - nothing sent".into();
        let id = self.id.clone();
        let owner = cx.entity().downgrade();
        window.open_alert_dialog(cx, move |dialog, window, _| {
            let layout = ui_layout::DialogLayout::new(window.viewport_size(), px(760.));
            let (apply, close, export) = (owner.clone(), owner.clone(), owner.clone());
            let (review, close_review) = (review.clone(), review.clone());
            let input = input.clone(); let effective = effective.clone(); let id = id.clone();
            let bytes = bytes.clone();
            layout.frame(dialog).title(tr("Confirm one-key SET"))
                .child("This may replace an existing value of any type. Only the frozen key/value below will be sent. No retry, rollback, replication or durability guarantee. Review expires after two minutes.")
                .child(layout.pane(px(300.)).child(TextView::markdown(format!("redis-set-review-{generation}"), preview.clone())
                    .selectable(true).scrollable(true).size_full()))
                .child(Button::new("redis-export-reviewed-value").small().label(tr("Export reviewed value")).on_click(move |_, _, cx| {
                    let _ = export.update(cx, |_, cx| cx.emit(ValueExport(bytes.clone())));
                }))
                .confirm().button_props(DialogButtonProps::default().show_cancel(true).ok_text(tr("Apply SET once")))
                .on_ok(move |_, _, cx| {
                    let Some(review) = review.as_ref().borrow_mut().take() else { return true; };
                    let _ = apply.update(cx, |this, cx| {
                        let fresh = this.service.writes.review(&effective, &this.context);
                        let matches = this.write.generation == generation && this.write.reviewing
                            && this.id == id && this.tab == 2 && !this.saving && !this.creating
                            && this.capture(cx).is_ok_and(|current| current == input)
                            && fresh.as_ref().is_ok_and(|current| current.scope() == review.scope() && current.value() == review.value());
                        this.write.reviewing = false;
                        if !matches {
                            this.write.status = "Write review changed or became unavailable; reopen and review again".into();
                            cx.notify(); return;
                        }
                        this.commit_write(review, cx);
                    });
                    true
                })
                .on_close(move |_, _, cx| {
                    let discarded = close_review.as_ref().borrow_mut().take().is_some();
                    let _ = close.update(cx, |this, cx| {
                        if this.write.generation == generation {
                            this.write.reviewing = false;
                            if discarded { this.write.status = "Review dismissed; no new write was sent".into(); }
                            cx.notify();
                        }
                    });
                })
        });
        cx.notify();
    }

    fn commit_write(&mut self, review: RedisWriteReview, cx: &mut Context<Self>) {
        let generation = self.write.generation;
        let stop = CancellationToken::new();
        self.write.scope = Some(review.scope());
        self.write.stop = Some(stop.clone());
        self.write.status =
            "Applying SET once; later editor changes do not change this operation".into();
        let service = self.service.writes.clone();
        let pending = self
            .runtime
            .spawn(async move { service.commit(review, stop).await });
        self.write.job = Some(cx.spawn(async move |this, cx| {
            let result = pending.await;
            let _ = this.update(cx, |view, cx| {
                if view.write.generation != generation {
                    return;
                }
                view.write.stop = None;
                view.write.status = match result {
                    Ok(Ok(observation)) => {
                        view.write.scope = Some(observation.scope);
                        let outcome = match observation.outcome {
                            RedisWriteOutcome::Applied => {
                                "Server acknowledged SET; not a durability guarantee".into()
                            }
                            RedisWriteOutcome::ConditionNotMet => {
                                "Condition not met; server did not change the key".into()
                            }
                            RedisWriteOutcome::Rejected => "Server rejected SET".into(),
                            RedisWriteOutcome::Unconfirmed(reason) => format!(
                                "SET unconfirmed ({reason:?}); key may have changed - no retry"
                            ),
                        };
                        format!(
                            "{outcome} | {:.2} ms",
                            observation.elapsed.as_secs_f64() * 1000.
                        )
                    }
                    Ok(Err(
                        rustman_application::protocol::redis::RedisError::CleanupUnconfirmed,
                    )) => "SET outcome and cleanup unconfirmed; retry Quit, not SET".into(),
                    Ok(Err(error)) => format!("Not admitted: {error}"),
                    Err(_) => "SET task failed; outcome unknown - no retry".into(),
                };
                cx.notify();
            });
        }));
        cx.notify();
    }
}
