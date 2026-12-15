use super::*;
use gpui_kit::component::{dialog::DialogButtonProps, input::Input, label::Label, WindowExt};
use rustman_application::{
    domain::{catalog::WorkspaceNetworkSettings, request::ProtocolDefinition},
    network_settings,
};

impl RustmanAppView {
    pub(super) fn edit_workspace_network(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let http = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("http://127.0.0.1:8080")
                .default_value(self.snapshot.network.http_proxy.clone())
        });
        let https = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("http://127.0.0.1:8080")
                .default_value(self.snapshot.network.https_proxy.clone())
        });
        let view = cx.entity();
        window.open_alert_dialog(cx, move |dialog, window, _| {
            let layout = ui_layout::DialogLayout::new(window.viewport_size(), px(620.));
            let http_save = http.clone(); let https_save = https.clone(); let view = view.clone();
            layout.frame(dialog).title(tr("Workspace HTTP proxies"))
                .child(layout.scrolling_form(px(280.)).gap(WORKSPACE_GAP)
                    .child(Label::new(tr("For HTTP destinations")))
                    .child(Input::new(&http).w_full())
                    .child(Label::new(tr("For HTTPS destinations (CONNECT)")))
                    .child(Input::new(&https).w_full())
                    .child(Label::new("Opt in with Use configured proxy in REST request settings. Empty values disable proxies. Apply persists this workspace override, replacing environment defaults. URLs are stored locally, including any credentials.").text_sm().whitespace_normal()))
                .confirm().button_props(DialogButtonProps::default().show_cancel(true).ok_text(tr("Apply")).cancel_text(tr("Cancel")))
                .on_ok(move |_, _, cx| {
                    let settings = WorkspaceNetworkSettings { http_proxy: http_save.read(cx).value().trim().into(), https_proxy: https_save.read(cx).value().trim().into() };
                    view.update(cx, |this, cx| {
                        if let Err(error) = network_settings::validate_workspace_network_settings(&settings) { this.set_local_error_message(error, cx); return false; }
                        this.queue_gui_intent(GuiIntent::SetWorkspaceNetwork { settings }, cx)
                    })
                })
        });
    }

    pub(super) fn graphql_operation_timeout_ms(&self, cx: &Context<Self>) -> u64 {
        let id = self.current_graphql_draft(cx).request_id;
        self.snapshot
            .sidebar
            .requests
            .iter()
            .find(|request| Some(&request.id) == id.as_ref())
            .and_then(|request| match &request.definition.protocol {
                ProtocolDefinition::Graphql(graphql) => Some(graphql.operation_timeout_ms),
                _ => None,
            })
            .unwrap_or(30_000)
    }

    pub(super) fn edit_graphql_timeout(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.current_graphql_draft(cx).request_id else {
            self.graphql.schema_lifecycle.invalidate();
            self.queue_active_graphql_update(cx);
            self.set_local_toast_message("Creating a GraphQL request; open options when ready", cx);
            return;
        };
        let timeout = self.graphql_operation_timeout_ms(cx).to_string();
        let input = cx.new(|cx| InputState::new(window, cx).default_value(timeout));
        let view = cx.entity();
        window.open_alert_dialog(cx, move |dialog, window, _| {
            let layout = ui_layout::DialogLayout::new(window.viewport_size(), px(520.));
            let input_save = input.clone(); let view = view.clone(); let id = id.clone();
            layout.frame(dialog).title(tr("GraphQL execution options"))
                .child(layout.scrolling_form(px(180.)).gap(WORKSPACE_GAP)
                    .child(Label::new(tr("Operation timeout (milliseconds)")))
                    .child(Input::new(&input).w_full())
                    .child(Label::new("100 to 300000 ms. Bounds queries, mutations and schema loading, not subscription lifetime. Save the request to persist changes.").text_sm().whitespace_normal()))
                .confirm().button_props(DialogButtonProps::default().show_cancel(true).ok_text(tr("Apply")).cancel_text(tr("Cancel")))
                .on_ok(move |_, _, cx| view.update(cx, |this, cx| {
                    match network_settings::graphql_operation_timeout(&input_save.read(cx).value()) {
                        Ok(timeout_ms) => this.queue_gui_intent(GuiIntent::SetGraphqlOperationTimeout { request_id: id.clone(), timeout_ms }, cx),
                        Err(error) => { this.set_local_error_message(error, cx); false }
                    }
                }))
        });
    }
}
