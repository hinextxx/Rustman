use super::*;
use gpui_kit::component::label::Label;

pub(super) const SAVED_LITERAL_HINT: &str = "Stored with the request and its recovery draft as plaintext. Masking hides the display; it does not encrypt data.";
pub(super) const SESSION_HINT: &str = "Session only: API key values, OAuth client secrets and tokens stay in memory. Provide them again after restarting Rustman.";
pub(super) const CLEAR_SESSION_HINT: &str = "Re-enter API key, OAuth, NATS and Redis credentials after clearing this session. NATS and Redis connections using them close. Saved passwords, tokens, headers, environments, history and service profiles stay on disk.";
pub(super) const GENERATED_CODE_HINT: &str = "Generated code can contain resolved credentials and other private request values. Review before copying, saving or sharing.";

pub(super) fn saved_literal_hint() -> Label {
    Label::new(SAVED_LITERAL_HINT).whitespace_normal().text_xs()
}

const POLICY_SECTIONS: &[(&str, &str)] = &[
    ("Session authentication", SESSION_HINT),
    ("Literal authorization", "REST/WebSocket Basic and Bearer, GraphQL legacy authorization, SSE Basic/Bearer, Socket.IO namespace credentials and MQTT passwords are plaintext request data, including recovery drafts. Masked fields are not encrypted. Prefer session Security/API Key/OAuth where supported."),
    ("Unavailable credentials", "Credential-free imports can remove authorization or leave values unavailable. Review authorization before sending and explicitly re-enter missing values. A blank placeholder does not mean a credential was recovered."),
    ("Other private content", "Environments, variables, manual headers, gRPC metadata, connection JSON, bodies, scripts and archived request history can contain plaintext secrets. Credentials in saved service profiles are plaintext fixture data: use test values only. SNMP communities are session-only. TLS profiles save paths, not certificate or private-key file contents."),
    ("Clearing values", CLEAR_SESSION_HINT),
    ("Exports and diagnostics", "Portable collection/workspace exports remove supported typed secrets and variable values, not secrets in arbitrary user content. Plaintext backups can include saved secrets but not session-only values. Generated code and raw traffic exports may expose resolved or echoed secrets. Safe error messages and Runner summaries are not raw traffic exporters."),
];

impl RustmanAppView {
    pub(super) fn open_credential_policy(&self, cx: &mut Context<Self>) {
        self.open_deferred_dialog(cx, |dialog, window, _| {
            let layout = ui_layout::DialogLayout::new(window.viewport_size(), px(720.));
            layout
                .frame(dialog)
                .title(tr("Credentials and private content"))
                .child(
                    layout
                        .scrolling_form(px(520.))
                        .gap_4()
                        .children(POLICY_SECTIONS.iter().map(|(title, detail)| {
                            v_flex()
                                .w_full()
                                .min_w_0()
                                .gap_1()
                                .child(Label::new(*title).font_weight(FontWeight::BOLD))
                                .child(Label::new(tr(detail)).whitespace_normal().text_sm())
                        })),
                )
        });
    }
}
