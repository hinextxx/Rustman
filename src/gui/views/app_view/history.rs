//! Bounded browsing state is independent of request selection and workspace snapshots.
use super::*;
use gpui_kit::component::{
    Disableable,
    label::Label,
    menu::{DropdownMenu, PopupMenuItem},
};
use rustman_application::{
    history::{HISTORY_PROTOCOLS, HistoryFilter, HistoryPage},
    records::SummaryCursor,
};

impl RustmanAppView {
    pub(super) fn reset_history_page(&mut self, cx: &mut Context<Self>) {
        self.right_panel.history_browser.after = None;
        self.right_panel.history_browser.previous.clear();
        self.right_panel.history_browser.page = Default::default();
        self.sync_history_groups();
        self.request_history_page(cx);
    }

    fn request_history_page(&mut self, cx: &mut Context<Self>) {
        let browser = &self.right_panel.history_browser;
        let intent = GuiIntent::BrowseHistory {
            filter: browser.filter.clone(),
            after: browser.after.clone(),
        };
        self.right_panel.history_browser.pending = self.queue_gui_intent(intent, cx);
        self.right_panel.history_browser.error = None;
        cx.notify();
    }

    pub(super) fn apply_history_page(
        &mut self,
        filter: HistoryFilter,
        after: Option<SummaryCursor>,
        result: Result<HistoryPage, String>,
        cx: &mut Context<Self>,
    ) {
        let browser = &mut self.right_panel.history_browser;
        if browser.filter != filter || browser.after != after {
            return;
        }
        browser.pending = false;
        match result {
            Ok(page) => {
                browser.page = page;
                browser.error = None;
            }
            Err(error) => browser.error = Some(error),
        }
        self.sync_history_groups();
        cx.notify();
    }

    pub(super) fn sync_history_groups(&mut self) {
        let items = self
            .right_panel
            .history_browser
            .page
            .items
            .iter()
            .map(|item| view_state::ViewHistoryItem {
                id: item.id.to_string(),
                method: item.method.clone(),
                url: item.endpoint.clone(),
                status_code: item.status.clone(),
                duration: item.duration.clone(),
                starred: item.starred,
            })
            .collect::<Vec<_>>();
        self.view.history_groups = if items.is_empty() {
            Vec::new()
        } else {
            vec![view_state::ViewHistoryGroup {
                label: "Newest first".into(),
                items,
            }]
        };
    }

    pub(super) fn render_history_controls(&self, cx: &Context<Self>) -> impl IntoElement {
        let browser = &self.right_panel.history_browser;
        let owner = cx.entity();
        h_flex()
            .p_2()
            .gap_1()
            .flex_wrap()
            .items_center()
            .child(
                Button::new("history-protocol")
                    .small()
                    .ghost()
                    .label(
                        browser
                            .filter
                            .protocol
                            .as_deref()
                            .unwrap_or("All protocols")
                            .replace('_', "."),
                    )
                    .dropdown_menu_with_anchor(
                        Anchor::TopRight,
                        workspace_menu(self.focus_handle.clone(), move |mut menu, _, _| {
                            for protocol in std::iter::once(None)
                                .chain(HISTORY_PROTOCOLS.iter().map(|p| Some((*p).to_string())))
                            {
                                let view = owner.clone();
                                menu = menu.item(
                                    PopupMenuItem::new(
                                        protocol
                                            .as_deref()
                                            .unwrap_or("All protocols")
                                            .replace('_', "."),
                                    )
                                    .on_click(
                                        move |_, _, cx| {
                                            view.update(cx, |this, cx| {
                                                this.right_panel.history_browser.filter.protocol =
                                                    protocol.clone();
                                                this.reset_history_page(cx);
                                            })
                                        },
                                    ),
                                );
                            }
                            menu
                        }),
                    ),
            )
            .child(div().flex_1())
            .child(
                Button::new("history-refresh")
                    .small()
                    .ghost()
                    .icon(IconName::RotateCw)
                    .tooltip(tr("Refresh newest history"))
                    .accessibility_label(tr("Refresh history"))
                    .on_click(cx.listener(|this, _, _, cx| this.reset_history_page(cx))),
            )
    }

    pub(super) fn render_history_pagination(&self, cx: &Context<Self>) -> impl IntoElement {
        let browser = &self.right_panel.history_browser;
        h_flex()
            .p_2()
            .gap_1()
            .items_center()
            .border_t_1()
            .border_color(cx.theme().border)
            .child(
                Label::new(if browser.pending {
                    "Loading history...".into()
                } else {
                    format!(
                        "{} shown / {} matches",
                        browser.page.items.len(),
                        browser.page.total
                    )
                })
                .text_xs()
                .flex_1(),
            )
            .child(
                Button::new("history-newer")
                    .small()
                    .ghost()
                    .icon(IconName::ChevronLeft)
                    .tooltip(tr("Newer history page"))
                    .accessibility_label(tr("Newer history page"))
                    .disabled(browser.pending || browser.previous.is_empty())
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(cursor) = this.right_panel.history_browser.previous.pop() {
                            this.right_panel.history_browser.after = cursor;
                            this.request_history_page(cx);
                        }
                    })),
            )
            .child(
                Button::new("history-older")
                    .small()
                    .ghost()
                    .icon(IconName::ChevronRight)
                    .tooltip(tr("Older history page"))
                    .accessibility_label(tr("Older history page"))
                    .disabled(browser.pending || browser.page.next.is_none())
                    .on_click(cx.listener(|this, _, _, cx| {
                        let browser = &mut this.right_panel.history_browser;
                        if let Some(cursor) = browser.page.next.clone() {
                            browser.previous.push(browser.after.clone());
                            browser.after = Some(cursor);
                            this.request_history_page(cx);
                        }
                    })),
            )
    }
}
