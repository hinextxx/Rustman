use super::*;
use gpui_kit::component::{dialog::DialogButtonProps, WindowExt};
use std::{cell::RefCell, rc::Rc};

#[derive(Clone)]
struct WriteCapture {
    generation: uuid::Uuid,
    id: Option<String>,
    input: RedisDefinition,
    profiles: Vec<TlsProfile>,
}

impl WriteCapture {
    fn effective(&self) -> RedisDefinition {
        let mut draft = self.input.clone();
        draft.write.get_or_insert_with(Default::default);
        draft
    }

    fn matches(&self, view: &RedisWorkspace, review: &RedisWriteReview, cx: &App) -> bool {
        view.write.generation == self.generation
            && view.write.reviewing
            && view.id == self.id
            && view.tab == 2
            && !view.saving
            && !view.creating
            && view.pending.is_none()
            && view.capture(cx).is_ok_and(|current| current == self.input)
            && view.options().tls_profiles == self.profiles
            && review.matches(&self.effective(), &view.context)
    }
}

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
        let options = self.options();
        let generation = uuid::Uuid::new_v4();
        let capture = WriteCapture {
            generation,
            id: self.id.clone(),
            input,
            profiles: options.tls_profiles.clone(),
        };
        let effective = capture.effective();
        let context = self.context.clone();
        let service = self.service.clone();
        let stop = CancellationToken::new();
        self.write.generation = generation;
        self.write.reviewing = true;
        self.write.stop = Some(stop.clone());
        self.write.status = tr("Preparing SET review. Nothing sent.").into();
        let owner = window.window_handle();
        let work = self.runtime.spawn(async move {
            service
                .review_write(&effective, &context, &options, stop)
                .await
        });
        self.write.job = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = cx.update_window(owner, |_, window, cx| {
                this.update(cx, |view, cx| {
                    if view.write.generation != generation {
                        return;
                    }
                    view.write.stop = None;
                    match result {
                        Ok(Ok(review))
                            if !window.has_active_dialog(cx)
                                && capture.matches(view, &review, cx) =>
                        {
                            view.show_review(capture, review, window, cx);
                            return;
                        }
                        Ok(Err(error)) => view.write.status = tr(&error).into(),
                        _ => view.write.status = tr("SET review unavailable. Review again.").into(),
                    }
                    view.write.reviewing = false;
                    cx.notify();
                })
            });
        }));
        cx.notify();
    }

    fn show_review(
        &mut self,
        capture: WriteCapture,
        review: RedisWriteReview,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let generation = capture.generation;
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
        self.write.status = "Review open - nothing sent".into();
        let owner = cx.entity().downgrade();
        window.open_alert_dialog(cx, move |dialog, window, _| {
            let layout = ui_layout::DialogLayout::new(window.viewport_size(), px(760.));
            let (apply, close, export) = (owner.clone(), owner.clone(), owner.clone());
            let (review, close_review) = (review.clone(), review.clone());
            let capture = capture.clone();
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
                        if this.write.generation != generation { return; }
                        let matches = capture.matches(this, &review, cx);
                        this.write.reviewing = false;
                        if !matches {
                            this.write.status = tr("SET review unavailable. Review again.").into();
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
