use super::*;
use rustman_application::protocol::redis::pubsub::RedisSubscriptionBinding;

impl RedisWorkspace {
    pub(in crate::gui::views::app_view::redis) fn toggle_subscription(
        &mut self,
        cx: &mut Context<Self>,
    ) {
        let panel = &mut self.pubsub;
        if panel.closing {
            return;
        }
        if let Some(stop) = &panel.stop {
            panel.closing = true;
            if panel.client.is_some() {
                panel.removal.cancel();
                panel.subscription_status =
                    "Unsubscribing; waiting for the broker acknowledgement...".into();
            } else {
                stop.cancel();
                panel.subscription_status = "Cancelling subscription handshake...".into();
            }
            cx.notify();
            return;
        }
        if self.saving || self.creating || self.pending.is_some() {
            return;
        }
        let prepared = self.capture(cx).and_then(|mut draft| {
            // Empty channel is valid, but only this explicit action grants execution authority.
            draft.pubsub.get_or_insert_with(Default::default);
            let endpoint = policy::connection_endpoint(&draft, &self.context)?;
            let binding = policy::prepare_subscription(&draft, &self.context)?;
            Ok((draft, endpoint, binding))
        });
        let (draft, endpoint, binding) = match prepared {
            Ok(prepared) => prepared,
            Err(error) => {
                self.pubsub.subscription_status = error;
                cx.notify();
                return;
            }
        };
        let (kind, bytes) = match &binding {
            RedisSubscriptionBinding::Exact(bytes) => ("channel", bytes),
            RedisSubscriptionBinding::Pattern(bytes) => ("pattern", bytes),
        };
        self.pubsub.subscription_scope =
            format!("{endpoint} | {kind}: {}", scope_preview(bytes));
        self.pubsub.clear_receipts();
        self.pubsub.subscription_status = "Subscribing; waiting for acknowledgement...".into();
        let generation = uuid::Uuid::new_v4();
        self.pubsub.generation = generation;
        let stop = CancellationToken::new();
        let removal = CancellationToken::new();
        self.pubsub.stop = Some(stop.clone());
        self.pubsub.removal = removal.clone();
        let service = self.service.clone();
        let context = self.context.clone();
        let options = self.options();
        let attempt = stop.clone();
        let runtime = self.runtime.clone();
        let connect = runtime.spawn(async move {
            service.subscribe_definition(&draft, &context, &options, attempt).await
        });
        self.pubsub.job = Some(cx.spawn(async move |this, cx| {
            let (client, mut inbox) = match connect.await {
                Ok(Ok(connection)) => connection,
                result => {
                    let error = match result { Ok(Err(error)) => tr(&error).to_owned(), _ => "Subscription task failed".into() };
                    let _ = this.update(cx, |view, cx| {
                        if view.pubsub.generation == generation {
                            view.pubsub.stop = None;
                            view.pubsub.closing = false;
                            view.pubsub.subscription_status = error;
                            cx.notify();
                        }
                    });
                    return;
                }
            };
            let mut state = client.state();
            let attached = this.update(cx, |view, cx| {
                if view.pubsub.generation != generation || view.pubsub.closing { return false; }
                view.pubsub.client = Some(client.clone());
                view.pubsub.subscription_status = "Subscribed - no replay; database selection does not isolate PubSub".into();
                cx.notify();
                true
            }).unwrap_or(false);
            if !attached { stop.cancel(); }
            let mut turn = EventTurnBudget::default();
            let reason = loop {
                if let RedisState::Closed(error) = state.borrow().clone() {
                    break error.map(|error| error.to_string()).unwrap_or_else(|| "Subscription closed".into());
                }
                tokio::select! {
                    biased;
                    _ = stop.cancelled() => break "Subscription closed locally - no automatic reconnect".into(),
                    _ = removal.cancelled() => {
                        let closing = client.clone();
                        let cancellation = stop.child_token();
                        // Stop polling the inbox during removal: an early None is a delivery fence,
                        // not permission to close the connection before its unsubscribe ACK.
                        let removed = runtime.spawn(async move { closing.unsubscribe(cancellation).await }).await;
                        break match removed {
                            Ok(Ok(())) => "Unsubscribe acknowledged; connection closed".into(),
                            Ok(Err(error)) => format!("Unsubscribe not confirmed: {error}"),
                            Err(_) => "Unsubscribe task failed; acknowledgement unavailable".into(),
                        };
                    },
                    changed = state.changed() => if changed.is_err() { break "Subscription state closed".into(); },
                    message = inbox.recv() => match message {
                        Some(message) => {
                            if this.update(cx, |view, cx| {
                                if view.pubsub.generation == generation && !view.pubsub.closing
                                    && view.pubsub.client.as_ref().is_some_and(|client| client.accepts(&message)) {
                                    view.pubsub.receive(message);
                                    cx.notify();
                                }
                            }).is_err() { break "Subscription editor closed".into(); }
                            if turn.consume() {
                                cx.background_executor().timer(Duration::from_millis(1)).await;
                            }
                        },
                        None => break match state.borrow().clone() {
                            RedisState::Closed(Some(error)) => error.to_string(),
                            _ => "Subscription inbox closed".into(),
                        },
                    }
                }
            };
            let cleanup = runtime.spawn(async move { client.close().await }).await;
            let _ = this.update(cx, |view, cx| {
                if view.pubsub.generation != generation { return; }
                view.pubsub.client = None;
                view.pubsub.stop = None;
                view.pubsub.closing = false;
                view.pubsub.subscription_status = if matches!(cleanup, Ok(Ok(()))) { reason }
                    else { "Subscription cleanup was not acknowledged; retry Quit".into() };
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(in crate::gui::views::app_view::redis) fn publish(&mut self, cx: &mut Context<Self>) {
        if self.saving
            || self.creating
            || self.pending.is_some()
            || self.pubsub.publish_stop.is_some()
        {
            return;
        }
        let mut draft = match self.capture(cx) {
            Ok(draft) => draft,
            Err(error) => {
                self.pubsub.publish_status = error;
                self.pubsub.publish_scope = None;
                cx.notify();
                return;
            }
        };
        draft.publication.get_or_insert_with(Default::default);
        self.pubsub.publish_scope = None;
        self.pubsub.publish_status =
            "Publishing once; editing the draft does not change this operation".into();
        let generation = uuid::Uuid::new_v4();
        self.pubsub.publish_generation = generation;
        let stop = CancellationToken::new();
        self.pubsub.publish_stop = Some(stop.clone());
        let service = self.service.clone();
        let context = self.context.clone();
        let options = self.options();
        let work = self.runtime.spawn(async move {
            let prepared = service.prepare_publication(&draft, &context, &options, stop.clone()).await?;
            let scope = prepared.scope();
            let result = service.publications.publish(prepared, stop).await;
            Ok::<_, String>((scope, result))
        });
        self.pubsub.publish_job = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |view, cx| {
                if view.pubsub.publish_generation != generation { return; }
                view.pubsub.publish_stop = None;
                let outcome = match result {
                    Ok(Ok((scope, outcome))) => {
                        view.pubsub.publish_scope = Some(scope);
                        outcome
                    }
                    preparation => {
                        view.pubsub.publish_status = match preparation {
                            Ok(Err(error)) => tr(&error).to_owned(),
                            _ => "Publication task failed; outcome unknown - no retry".into(),
                        };
                        cx.notify();
                        return;
                    }
                };
                view.pubsub.publish_status = match outcome {
                    Ok(observation) => {
                        let outcome = match observation.outcome {
                            RedisPublishOutcome::Confirmed { receivers } => format!("Broker confirmed {receivers} receiver(s); not processing or durability"),
                            RedisPublishOutcome::Rejected => "Broker rejected publication".into(),
                            RedisPublishOutcome::Unconfirmed(reason) => format!("Publication unconfirmed ({reason:?}); may have been delivered - no retry"),
                        };
                        format!("{outcome} | {:.2} ms", observation.elapsed.as_secs_f64() * 1000.)
                    }
                    Err(rustman_application::protocol::redis::RedisError::CleanupUnconfirmed) =>
                        "Publication outcome and cleanup unconfirmed; retry Quit, not Publish".into(),
                    Err(error) => format!("Not admitted: {error}"),
                };
                cx.notify();
            });
        }));
        cx.notify();
    }
}

pub(super) fn scope_preview(bytes: &[u8]) -> String {
    let preview = &bytes[..bytes.len().min(64)];
    let text = std::str::from_utf8(preview)
        .ok()
        .filter(|value| !value.chars().any(char::is_control));
    let value = text
        .map(str::to_owned)
        .unwrap_or_else(|| format!("Hex {}", SocketEncoding::Hex.display(preview)));
    format!(
        "{} B [{}{}]",
        bytes.len(),
        value,
        if preview.len() < bytes.len() {
            "..."
        } else {
            ""
        }
    )
}
