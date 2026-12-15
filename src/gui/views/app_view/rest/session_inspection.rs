use super::*;
use gpui_kit::component::{label::Label, list::ListItem, Disableable as _, StyledExt as _};
use rustman_application::http_session::{CookieAction, HttpSessionInspection};

pub(in crate::gui::views::app_view) struct InspectionState {
    id: uuid::Uuid,
    busy: bool,
    confirm_clear: bool,
    snapshot: Option<HttpSessionInspection>,
}

impl InspectionState {
    fn apply(&mut self, id: uuid::Uuid, snapshot: HttpSessionInspection) {
        if self.id != id {
            return;
        }
        self.busy = false;
        self.snapshot = Some(snapshot);
    }
}

impl RustmanAppView {
    pub(in crate::gui::views::app_view) fn open_http_session_inspection(
        &mut self,
        cx: &mut Context<Self>,
    ) {
        if !self.flush_active_rest_request(cx) {
            return;
        }
        let state = cx.new(|_| InspectionState {
            id: uuid::Uuid::new_v4(),
            busy: false,
            confirm_clear: false,
            snapshot: None,
        });
        self.rest.http_inspection = Some(state.downgrade());
        self.refresh_http_session_inspection(&state, CookieAction::Inspect, cx);
        let view = cx.entity();
        self.open_deferred_dialog(cx, move |dialog, window, cx| {
            let layout = ui_layout::DialogLayout::new(window.viewport_size(), px(800.));
            let data = state.read(cx);
            let busy = data.busy;
            let confirm_clear = data.confirm_clear;
            let refresh_view = view.clone();
            let refresh_state = state.clone();
            let clear_view = view.clone();
            let clear_state = state.clone();
            let mut body = layout.content().gap_3()
                .child(Label::new("Session-only cookies. Values stay hidden. Remove/clear affects future requests; an in-flight response can set cookies again.").whitespace_normal())
                .child(h_flex().gap_2()
                    .child(Button::new("http-session-refresh").label(tr("Refresh")).disabled(busy).on_click(move |_, _, cx| {
                        refresh_view.update(cx, |this, cx| this.refresh_http_session_inspection(&refresh_state, CookieAction::Inspect, cx));
                    }))
                    .child(Button::new("http-session-clear").label(if confirm_clear { "Confirm clear all cookies" } else { "Clear all cookies" }).disabled(busy)
                        .on_click(move |_, window, cx| {
                            if clear_state.read(cx).confirm_clear {
                                clear_view.update(cx, |this, cx| this.refresh_http_session_inspection(&clear_state, CookieAction::Clear, cx));
                            } else {
                                clear_state.update(cx, |state, cx| { state.confirm_clear = true; cx.notify(); });
                                window.refresh();
                            }
                        })));
            if busy { body = body.child(Label::new(tr("Refreshing inspection..."))); }
            if let Some(snapshot) = &data.snapshot {
                body = body.child(Label::new(tr("Pre-script request context")).font_semibold())
                    .child(Label::new("No scripts, requests or body files are executed/read. Path, query/header values and body are hidden. TLS file validity and script-generated changes are checked only on Send.").whitespace_normal().text_sm());
                body = body.child(Label::new(match &snapshot.context {
                    Ok(context) => format!("{} {}\nAuthorization: {} | Cookies: {} | Redirects: {} | Proxy: {}\nTLS profile selected: {} | Insecure TLS: {} | Timeout: {} ms\nHeaders: {}\nQuery keys: {}", context.method, context.origin, context.authorization, context.cookies_enabled, context.follow_redirects, context.proxy_enabled, context.tls_profile_selected, context.insecure_tls, context.timeout_ms, context.header_names.join(", "), context.query_names.join(", ")),
                    Err(message) => format!("Request context unavailable: {message}"),
                }).whitespace_normal());
                match &snapshot.cookies {
                    Err(message) => body = body.child(Label::new(message.clone()).whitespace_normal()),
                    Ok(inventory) => {
                        body = body.child(Label::new(format!("Cookies: showing {} of {}", inventory.entries.len(), inventory.total)).font_semibold());
                        if inventory.total == 0 { body = body.child(Label::new("No session cookies. Send a request with Store cookies enabled to populate this jar.").whitespace_normal()); }
                        for (index, cookie) in inventory.entries.iter().enumerate() {
                            let remove_view = view.clone();
                            let remove_state = state.clone();
                            let key = cookie.key.clone();
                            body = body.child(ListItem::new(("session-cookie", index)).child(
                                h_flex().w_full().min_w_0().gap_3()
                                    .child(v_flex().flex_1().min_w_0().gap_1()
                                        .child(Label::new(format!("{} = [hidden]", key.name)).whitespace_normal())
                                        .child(Label::new(format!("Domain: {} | Path: {}\nHost only: {} | Secure: {} | HttpOnly: {} | SameSite: {}\nExpires: {}", key.domain, key.path, cookie.host_only, cookie.secure, cookie.http_only, cookie.same_site, cookie.expires)).whitespace_normal().text_sm()))
                                    .child(Button::new(("session-cookie-remove", index)).label(tr("Remove")).disabled(busy).on_click(move |_, _, cx| {
                                        remove_view.update(cx, |this, cx| this.refresh_http_session_inspection(&remove_state, CookieAction::Remove(key.clone()), cx));
                                    }))));
                        }
                    }
                }
            }
            layout.frame(dialog).title(tr("HTTP session inspection"))
                .child(layout.pane(px(440.)).overflow_y_scrollbar().child(body))
        });
    }

    fn refresh_http_session_inspection(
        &mut self,
        state: &Entity<InspectionState>,
        action: CookieAction,
        cx: &mut Context<Self>,
    ) {
        if state.read(cx).busy {
            return;
        }
        let id = state.read(cx).id;
        let variables = self.collect_key_value_items(KeyValueKind::Variables, cx);
        if self.queue_gui_intent(
            GuiIntent::InspectHttpSession {
                id,
                request_id: self.rest.active_request_id.clone(),
                variables,
                action,
            },
            cx,
        ) {
            state.update(cx, |state, cx| {
                state.busy = true;
                state.confirm_clear = false;
                cx.notify();
            });
        }
    }

    pub(in crate::gui::views::app_view) fn apply_http_session_inspection(
        &mut self,
        id: uuid::Uuid,
        snapshot: HttpSessionInspection,
        cx: &mut Context<Self>,
    ) {
        if let Some(state) = self
            .rest
            .http_inspection
            .as_ref()
            .and_then(gpui_kit::WeakEntity::upgrade)
        {
            state.update(cx, |state, cx| {
                state.apply(id, snapshot);
                cx.notify();
            });
        }
        cx.notify();
    }
}
