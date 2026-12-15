use super::*;
use gpui_kit::component::{checkbox::Checkbox, select::Select};
use rustman_application::simulator::LiveEventTarget;

impl EventComposer {
    pub(super) fn selected_target(&self) -> Result<LiveEventTarget, String> {
        if self.recipient_scope == "All current peers" {
            return Ok(LiveEventTarget::All);
        }
        let target = LiveEventTarget::Selected {
            peer_ids: self.selected_peers.iter().cloned().collect(),
        };
        target.validate().map_err(|e| e.user_message())?;
        if self
            .selected_peers
            .iter()
            .any(|id| !self.peer_ids.contains(id))
        {
            return Err("Some selected peers are unavailable. Refresh and review selection; no broadcast fallback.".into());
        }
        Ok(target)
    }
    pub(super) fn refresh_peers(&mut self, cx: &mut Context<Self>) {
        if self.peers_pending || self.pending || !self.valid(cx) {
            return;
        }
        self.peers_pending = true;
        let controller = self.controller.clone();
        let id = self.id.clone();
        let job = tokio::spawn(async move { controller.live_peers(id).await });
        cx.spawn(async move |this,cx| {
            let result=job.await;
            let _=this.update(cx,|this,cx| {
                this.peers_pending=false;
                if !this.valid(cx) { this.status="Instance retired; peer inventory discarded.".into(); }
                else { match result {
                    Ok(Ok(snapshot)) if snapshot.simulator_id == this.id => {
                        this.peer_ids=snapshot.peer_ids;
                        this.peer_total=snapshot.total;
                        this.status="Peer inventory refreshed. IDs are temporary receivers, not delivery confirmation.".into();
                    }
                    Ok(Err(error)) => this.status=error.user_message(),
                    _ => this.status="Peer inventory unavailable; no event sent.".into(),
                } }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
    pub(super) fn render_recipients(&self, cx: &Context<Self>) -> impl IntoElement {
        let disabled = self.pending || self.peers_pending || !self.valid(cx);
        let mut panel = v_flex().gap_1().flex_shrink_0().child(
            h_flex()
                .gap_2()
                .items_center()
                .flex_wrap()
                .child(
                    div()
                        .w(px(190.))
                        .child(Select::new(&self.recipient_scope_select).disabled(disabled)),
                )
                .child(
                    Button::new("service-refresh-peers")
                        .small()
                        .label(tr("Refresh peers"))
                        .loading(self.peers_pending)
                        .disabled(disabled)
                        .on_click(cx.listener(|this, _, _, cx| this.refresh_peers(cx))),
                )
                .child(
                    Label::new(format!(
                        "Last refresh: {} peers / {} listed; {} selected",
                        self.peer_total,
                        self.peer_ids.len(),
                        self.selected_peers.len()
                    ))
                    .text_xs(),
                ),
        );
        if self.recipient_scope == "Selected peers" {
            panel = panel.child(
                h_flex()
                    .gap_1()
                    .flex_wrap()
                    .child(
                        Button::new("service-select-listed-peers")
                            .small()
                            .label(tr("Select listed"))
                            .disabled(disabled || self.peer_ids.is_empty())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.selected_peers = this.peer_ids.iter().cloned().collect();
                                this.status = "Listed receivers selected; nothing sent.".into();
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("service-clear-selected-peers")
                            .small()
                            .label(tr("Clear selection"))
                            .disabled(disabled || self.selected_peers.is_empty())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.selected_peers.clear();
                                this.status = "Recipient selection cleared; nothing sent.".into();
                                cx.notify();
                            })),
                    ),
            );
            let mut ids = self.peer_ids.clone();
            ids.extend(
                self.selected_peers
                    .iter()
                    .filter(|id| !self.peer_ids.contains(id))
                    .cloned(),
            );
            let mut rows = v_flex().gap_1();
            if ids.is_empty() {
                rows = rows.child(
                    Label::new(tr("No current peers. Connect to the manual endpoint and refresh."))
                        .text_sm()
                        .whitespace_normal(),
                );
            }
            for (index, id) in ids.into_iter().enumerate() {
                let current = self.peer_ids.contains(&id);
                let selected = self.selected_peers.contains(&id);
                let label = format!(
                    "{}{}",
                    if current { "Receiver " } else { "Unavailable " },
                    id
                );
                rows = rows.child(
                    Checkbox::new(("service-peer", index))
                        .label(label)
                        .checked(selected)
                        .disabled(disabled || (!current && !selected))
                        .on_click(cx.listener(move |this, checked, _, cx| {
                            if *checked && current && this.selected_peers.len() < 128 {
                                this.selected_peers.insert(id.clone());
                            } else {
                                this.selected_peers.remove(&id);
                            }
                            this.status = "Recipient selection changed; nothing sent.".into();
                            cx.notify();
                        })),
                );
            }
            panel = panel.child(
                div()
                    .id("service-peer-list")
                    .h(px(96.))
                    .overflow_y_scrollbar()
                    .child(rows),
            );
        }
        panel
    }
}
