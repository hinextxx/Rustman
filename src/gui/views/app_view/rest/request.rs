use gpui_kit::component::input::{Editor, EditorState};
use super::*;
use crate::gui::snapshot::KeyValueItem;
use crate::gui::views::app_view::view_state::ViewKeyValue;
use gpui_kit::component::description_list::DescriptionList;
use gpui_kit::component::group_box::{GroupBox, GroupBoxVariants};
use gpui_kit::component::input::Input;
use gpui_kit::component::label::Label;
use gpui_kit::component::select::Select;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::Disableable;

fn rest_request_options_show_empty_state(active_count: usize, editor_row_count: usize) -> bool {
    active_count == 0 && editor_row_count == 0
}

const REST_AUTH_HELPER_WIDTH: Pixels = px(220.);
const REST_AUTH_HELPER_PADDING: Pixels = PANEL_PADDING;

fn rest_auth_helper_text(text: &'static str) -> Label {
    // Resolve the native DescriptionList's intrinsic width before measuring wrapped prose.
    Label::new(text)
        .w(REST_AUTH_HELPER_WIDTH - REST_AUTH_HELPER_PADDING * 2.)
        .min_w_0()
        .whitespace_normal()
}

fn rest_auth_helper(header: &'static str, cx: &Context<RustmanAppView>) -> GroupBox {
    let descriptions = DescriptionList::vertical()
        .small()
        .columns(1)
        .bordered(false)
        .item(
            "Header",
            rest_auth_helper_text(header).into_any_element(),
            1,
        )
        .item(
            "Apply",
            rest_auth_helper_text("Generated when the request is sent.").into_any_element(),
            1,
        )
        .item(
            "Support",
            rest_auth_helper_text("Applied to this request only.").into_any_element(),
            1,
        );
    GroupBox::new()
        .fill()
        .title(
            Label::new(tr("How it works"))
                .text_xs()
                .text_color(cx.theme().muted_foreground),
        )
        .content_style(StyleRefinement::default().p(REST_AUTH_HELPER_PADDING))
        .child(descriptions)
}

pub(in crate::gui::views::app_view) fn rest_docs_url() -> &'static str {
    "https://docs.hoppscotch.io/documentation/features/rest-api-testing"
}

pub(in crate::gui::views::app_view) fn rest_body_docs_url() -> &'static str {
    "https://docs.hoppscotch.io/documentation/getting-started/rest/uploading-data"
}

pub(in crate::gui::views::app_view) fn rest_authorization_docs_url() -> &'static str {
    "https://docs.hoppscotch.io/documentation/features/authorization"
}

pub(in crate::gui::views::app_view) fn rest_script_docs_url(
    script_kind: RestScriptKind,
) -> &'static str {
    match script_kind {
        RestScriptKind::PreRequest => {
            "https://docs.hoppscotch.io/documentation/getting-started/rest/pre-request-scripts"
        }
        RestScriptKind::PostRequest => {
            "https://docs.hoppscotch.io/documentation/getting-started/rest/tests"
        }
    }
}

pub(in crate::gui::views::app_view) fn rest_bulk_text(rows: &[KeyValueItem]) -> String {
    rows.iter()
        .filter(|row| row.enabled)
        .map(|row| {
            if row.value.trim().is_empty() {
                row.key.trim().to_string()
            } else {
                format!("{}: {}", row.key.trim(), row.value.trim())
            }
        })
        .filter(|line| !line.trim().is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

pub(in crate::gui::views::app_view) fn rest_rows_from_bulk_text(text: &str) -> Vec<KeyValueItem> {
    text.lines()
        .filter_map(|line| {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                return None;
            }

            let (key, value) = match trimmed.split_once(':') {
                Some((key, value)) => (key.trim(), value.trim()),
                None => (trimmed, ""),
            };

            if key.is_empty() && value.is_empty() {
                return None;
            }

            Some(KeyValueItem {
                key: key.to_string(),
                value: value.to_string(),
                enabled: true,
            })
        })
        .collect()
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum RestAuthKind {
    OAuth,
    ApiKey,
    NoAuth,
    Basic,
    Bearer,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::gui::views::app_view) enum RestScriptKind {
    PreRequest,
    PostRequest,
}

impl RestScriptKind {
    fn id_suffix(self) -> usize {
        match self {
            RestScriptKind::PreRequest => 0,
            RestScriptKind::PostRequest => 1,
        }
    }
}

struct RestScriptSnippet {
    name: &'static str,
    script: &'static str,
}

const PRE_REQUEST_SNIPPETS: &[RestScriptSnippet] = &[
    RestScriptSnippet {
        name: "Environment: Set an environment variable",
        script: "\n\n// Set an environment variable when one is selected\nif (env) {\n    env.variable = \"value\";\n} else {\n    console.log(\"No environment selected\");\n}",
    },
    RestScriptSnippet {
        name: "Environment: Set timestamp variable",
        script: "\n\n// Set timestamp variable when an environment is selected\nif (env) {\n    env.timestamp = Date.now().toString();\n} else {\n    console.log(\"No environment selected\");\n}",
    },
    RestScriptSnippet {
        name: "Environment: Set random number variable",
        script: "\n\n// Set random number variable when an environment is selected\nif (env) {\n    env.randomNumber = Math.floor(Math.random() * 1000).toString();\n} else {\n    console.log(\"No environment selected\");\n}",
    },
];

const POST_REQUEST_SNIPPETS: &[RestScriptSnippet] = &[
    RestScriptSnippet {
        name: "Test: Status code is successful",
        script: "\n\n// Verify the response status\npw.test(\"Status code is 2xx\", () => {\n    pw.expect(pw.response.status).toBeLevel2xx();\n});",
    },
    RestScriptSnippet {
        name: "Test: Response body is valid JSON",
        script: "\n\n// Verify the response body\npw.test(\"Response body is valid JSON\", () => {\n    pw.expect(pw.response.body).toBeType(\"object\");\n});",
    },
    RestScriptSnippet {
        name: "Environment: Set an environment variable",
        script: "\n\n// Set an environment variable when one is selected\nif (env) {\n    pw.env.set(\"variable\", \"value\");\n} else {\n    console.log(\"No environment selected\");\n}",
    },
    RestScriptSnippet {
        name: "Response: Log status",
        script: "\n\n// Log the response status\nconsole.log(response.status_code || \"No status\");",
    },
    RestScriptSnippet {
        name: "Response: Log body",
        script: "\n\n// Log the response body\npretty_print(response.body);",
    },
    RestScriptSnippet {
        name: "Response: Log headers",
        script: "\n\n// Log all response headers\npretty_print(response.headers);",
    },
    RestScriptSnippet {
        name: "Response: Log cookies",
        script: "\n\n// Log response cookies\npretty_print(response.cookies);",
    },
];

fn rest_body_show_empty_state(content_type: Option<&str>) -> bool {
    matches!(content_type, None | Some("None"))
}

pub(in crate::gui::views::app_view) fn rest_body_prettify_value(
    content_type: Option<&str>,
    value: &str,
) -> Option<String> {
    if !matches!(content_type, Some("JSON")) {
        return None;
    }

    serde_json::from_str::<serde_json::Value>(value)
        .ok()
        .and_then(|json| serde_json::to_string_pretty(&json).ok())
}

pub(in crate::gui::views::app_view) fn rest_body_editor_placeholder(
    content_type: Option<&str>,
) -> &'static str {
    tr(match content_type {
        Some("File") => "Enter or choose a local file path",
        Some("Raw") => "Enter plain text",
        Some("JSON") => "Enter JSON",
        Some("XML") => "Enter XML",
        Some("HTML") => "Enter HTML",
        Some("JavaScript") => "Enter JavaScript",
        _ => "This request does not have a text body",
    })
}

pub(in crate::gui::views::app_view) fn rest_body_from_editor(
    content_type: Option<&str>,
    value: String,
    form_rows: Vec<KeyValueItem>,
) -> RequestBodyItem {
    match content_type {
        Some("Multipart") => RequestBodyItem::Multipart(form_rows),
        Some("Form") => RequestBodyItem::Form(form_rows),
        Some("File") => RequestBodyItem::File(value),
        Some("Raw") => RequestBodyItem::Raw(value),
        Some("JSON") => RequestBodyItem::Json(value),
        Some("XML") => RequestBodyItem::Xml(value),
        Some("HTML") => RequestBodyItem::Html(value),
        Some("JavaScript") => RequestBodyItem::Javascript(value),
        _ => RequestBodyItem::None,
    }
}

pub(in crate::gui::views::app_view) fn rest_request_timeout_ms(value: &str) -> Option<u32> {
    value
        .trim()
        .parse::<u32>()
        .ok()
        .filter(|timeout| *timeout > 0)
}

fn rest_content_type_override_value(headers: &[ViewKeyValue]) -> Option<String> {
    headers
        .iter()
        .rev()
        .find(|header| header.enabled && header.key.trim().eq_ignore_ascii_case("content-type"))
        .map(|header| header.value.trim().to_string())
        .filter(|value| !value.is_empty())
}

pub(in crate::gui::views::app_view) fn rest_has_content_type_header(rows: &[KeyValueItem]) -> bool {
    rows.iter()
        .any(|row| row.key.trim().eq_ignore_ascii_case("content-type"))
}

fn rest_auth_kind_from_select_value(value: Option<&str>) -> RestAuthKind {
    match value {
        Some("OAuth 2.0") => RestAuthKind::OAuth,
        Some("API Key") => RestAuthKind::ApiKey,
        Some("Basic") => RestAuthKind::Basic,
        Some("Bearer") => RestAuthKind::Bearer,
        _ => RestAuthKind::NoAuth,
    }
}

pub(in crate::gui::views::app_view) fn rest_auth_select_value(
    auth: &crate::gui::snapshot::AuthorizationItem,
) -> &'static str {
    match auth {
        crate::gui::snapshot::AuthorizationItem::OAuth(_) => "OAuth 2.0",
        crate::gui::snapshot::AuthorizationItem::ApiKey(_) => "API Key",
        crate::gui::snapshot::AuthorizationItem::None => "No Auth",
        crate::gui::snapshot::AuthorizationItem::Basic { .. } => "Basic",
        crate::gui::snapshot::AuthorizationItem::Bearer { .. } => "Bearer",
    }
}

pub(in crate::gui::views::app_view) fn rest_auth_selection_changed(
    selected: Option<&str>, current: &crate::gui::snapshot::AuthorizationItem,
) -> bool {
    selected.unwrap_or("No Auth") != rest_auth_select_value(current)
}

pub(in crate::gui::views::app_view) fn rest_auth_from_editor(
    selected: Option<&str>,
    username: &str,
    password: &str,
    token: &str,
) -> crate::gui::snapshot::AuthorizationItem {
    match selected {
        Some("OAuth 2.0") => crate::gui::snapshot::AuthorizationItem::OAuth(Default::default()),
        Some("API Key") => crate::gui::snapshot::AuthorizationItem::ApiKey(Default::default()),
        Some("Basic") => crate::gui::snapshot::AuthorizationItem::Basic {
            username: username.to_string(),
            password: password.to_string(),
        },
        Some("Bearer") => crate::gui::snapshot::AuthorizationItem::Bearer {
            token: token.to_string(),
        },
        _ => crate::gui::snapshot::AuthorizationItem::None,
    }
}

fn rest_script_snippets(script_kind: RestScriptKind) -> &'static [RestScriptSnippet] {
    match script_kind {
        RestScriptKind::PreRequest => PRE_REQUEST_SNIPPETS,
        RestScriptKind::PostRequest => POST_REQUEST_SNIPPETS,
    }
}

pub(in crate::gui::views::app_view) fn rest_script_append_value(
    current: &str,
    snippet: &str,
) -> String {
    format!("{current}{snippet}")
}

impl RustmanAppView {
    pub(super) fn render_request_settings_panel(&self, window: &Window, cx: &Context<Self>) -> impl IntoElement {
        let settings = &self.active_request().settings;
        let setting_label = |title: &'static str, detail: &'static str| {
            v_flex().id(format!("request-setting-{title}")).gap_1().child(Label::new(tr(title)).text_sm()).child(
                Label::new(tr(detail))
                    .text_xs()
                    .text_color(cx.theme().muted_foreground),
            )
        };
        let setting_switch = |id: &'static str, kind: RestRequestSettingKind, checked: bool| {
            Switch::new(id).checked(checked).on_click(cx.listener(
                move |this, checked: &bool, _, cx| {
                    this.set_rest_request_setting(kind, *checked, cx);
                },
            ))
        };

        v_flex()
            .w_full()
            .h(super::super::ui_layout::request_settings_height(window.viewport_size().height))
            .flex_shrink_0()
            .min_h_0()
            .overflow_hidden()
            .rounded(cx.theme().radius)
            .border_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().background)
            .child(
                h_flex()
                    .flex_shrink_0()
                    .items_center()
                    .justify_between()
                    .px_3()
                    .py_2()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(Label::new(tr("Request settings")).text_sm().font_weight(gpui_kit::FontWeight::BOLD))
                    .child(
                        Button::new("close-request-settings")
                            .xsmall()
                            .ghost()
                            .icon(Icon::new(IconName::Close).size(px(13.)))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.toggle_rest_request_settings(window, cx);
                            })),
                    ),
            )
            .child(
                fill_scroll_viewport("request-settings-body", div().w_full().flex_shrink_0().child(DescriptionList::new()
                    .columns(2)
                    .label_width(px(210.))
                    .bordered(false)
                    .item(
                        setting_label("Collection defaults", "Explicit header and session-auth inheritance; exact-origin scope. Saved separately from the request.").into_any_element(),
                        Button::new("request-http-defaults").label(tr("Edit / inspect defaults")).icon(IconName::Settings2)
                            .on_click(cx.listener(|this, _, window, cx| this.open_request_http_defaults(window, cx))).into_any_element(),
                        2,
                    )
                    .item(
                        setting_label("HTTP session", "Inspect session cookies and pre-script request context; values remain hidden.").into_any_element(),
                        Button::new("request-http-session").label(tr("Inspect session")).icon(IconName::Search)
                            .on_click(cx.listener(|this, _, _, cx| this.open_http_session_inspection(cx))).into_any_element(),
                        2,
                    )
                    .item(
                        setting_label("TLS certificate profile", "Exact HTTPS origin. Manage files in Settings > TLS Certificates.").into_any_element(),
                        Button::new("request-tls-profile").label(self.request_tls_profile_label())
                            .icon(IconName::CircleCheck).on_click(cx.listener(|this, _, window, cx| this.select_request_tls_profile(window, cx)))
                            .into_any_element(),
                        2,
                    )
                    .item(
                        setting_label("Use configured proxy", "Use the HTTP(S) proxy configured in Settings > HTTP Proxies.").into_any_element(),
                        setting_switch("request-setting-proxy", RestRequestSettingKind::UseProxy, settings.use_config_proxy)
                            .tooltip(tr("Missing scheme-specific proxy settings produce an explicit Send error."))
                            .into_any_element(),
                        1,
                    )
                    .item(
                        setting_label("Follow redirects", "Follow HTTP redirect responses.").into_any_element(),
                        setting_switch("request-setting-redirects", RestRequestSettingKind::AllowRedirects, settings.allow_redirects).into_any_element(),
                        1,
                    )
                    .item(
                        setting_label("Request timeout", "Maximum duration in milliseconds.").into_any_element(),
                        Input::new(&self.rest.request_timeout_input).w_full().into_any_element(),
                        1,
                    )
                    .item(
                        setting_label("Store cookies", "Keep received cookies for this application session.").into_any_element(),
                        setting_switch("request-setting-cookies", RestRequestSettingKind::StoreCookies, settings.store_received_cookies).into_any_element(),
                        1,
                    )
                    .item(
                        setting_label("Pretty response", "Format supported response bodies.").into_any_element(),
                        setting_switch("request-setting-pretty", RestRequestSettingKind::PrettyResponse, settings.pretty_print_response_content).into_any_element(),
                        1,
                    )
                    .item(
                        setting_label("Accept invalid certificates", "Disable TLS certificate validation.").into_any_element(),
                        setting_switch("request-setting-invalid-certs", RestRequestSettingKind::AcceptInvalidCerts, settings.accept_invalid_certs).into_any_element(),
                        1,
                    )
                    .item(
                        setting_label("Accept invalid hostnames", "Disable TLS hostname validation.").into_any_element(),
                        setting_switch("request-setting-invalid-hostnames", RestRequestSettingKind::AcceptInvalidHostnames, settings.accept_invalid_hostnames).into_any_element(),
                        1,
                    ))),
            )
    }

    pub(super) fn render_params_table(&self, cx: &Context<Self>) -> impl IntoElement {
        let active_count = self
            .active_request()
            .params
            .iter()
            .filter(|item| {
                item.enabled && (!item.key.trim().is_empty() || !item.value.trim().is_empty())
            })
            .count();
        self.render_rest_key_value_panel(
            KeyValueKind::Params,
            "Query Params",
            &self.rest.params_editor.rows,
            active_count,
            cx,
        )
    }

    pub(super) fn render_body_tab(&self, cx: &Context<Self>) -> impl IntoElement {
        let content_type = self
            .rest
            .body_type_select
            .read(cx)
            .selected_value()
            .copied();
        let override_value = rest_content_type_override_value(&self.active_request().headers);
        let override_label = override_value
            .as_deref()
            .map(|value| format!("Overridden: {value}"))
            .unwrap_or_else(|| "Override".to_string());
        let is_form_body = content_type == Some("Form");

        v_flex()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .child(
                self.render_section_header(
                    cx,
                    "Content Type",
                    ui_layout::editor_actions()
                        .child(
                            div()
                                .w(px(180.))
                                .child(Select::new(&self.rest.body_type_select).xsmall()),
                        )
                        .child(
                            Button::new("body-override")
                                .xsmall()
                                .outline()
                                .label(override_label)
                                .icon(
                                    Icon::new(if override_value.is_some() {
                                        IconName::Info
                                    } else {
                                        IconName::Replace
                                    })
                                    .size(px(14.)),
                                )
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.open_rest_content_type_override(window, cx);
                                })),
                        ),
                ),
            )
            .child(if rest_body_show_empty_state(content_type) {
                centered_content(
                    "rest-body-empty",
                    self.render_empty_state_content(
                        cx,
                        "No request body configured",
                        "Choose a content type to start editing the request body.",
                    )
                    .child(
                        Button::new("rest-body-empty-docs")
                            .with_variant(ButtonVariant::Secondary)
                            .label(tr("Documentation"))
                            .icon(Icon::new(IconName::ExternalLink).size(px(12.)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.open_rest_body_docs(cx);
                            })),
                    ),
                )
                .into_any_element()
            } else if content_type == Some("Multipart") {
                self.render_multipart(cx).into_any_element()
            } else if is_form_body {
                let active_count = self
                    .active_request()
                    .body
                    .form_rows()
                    .map(count_enabled_rows)
                    .unwrap_or_default();
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .child(self.render_rest_key_value_panel(
                        KeyValueKind::BodyForm,
                        "Form Fields",
                        &self.rest.body_form_editor.rows,
                        active_count,
                        cx,
                    ))
                    .into_any_element()
            } else {
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .child(
                        self.render_section_header(
                            cx,
                            "Request body",
                            ui_layout::editor_actions()
                                .when(content_type == Some("File"), |this| {
                                    this.child(
                                        Button::new("rest-body-file-picker")
                                            .xsmall()
                                            .outline()
                                            .label(tr("Choose file"))
                                            .icon(Icon::new(IconName::FolderOpen).size(px(14.)))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.prompt_for_rest_body_file(cx);
                                            })),
                                    )
                                    .child(Button::new("rest-file-check").xsmall().ghost()
                                        .label(tr("Check file")).tooltip(tr("Inspect metadata without reading or sending the body"))
                                        .on_click(cx.listener(|this, _, _, cx| this.inspect_rest_file(cx))))
                                })
                                .child(
                                    Button::new("rest-body-docs")
                                        .xsmall()
                                        .ghost()
                                        .icon(Icon::new(IconName::BookOpen).size(px(14.)))
                                        .tooltip(tr("Open REST body documentation"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.open_rest_body_docs(cx);
                                        })),
                                )
                                .child(
                                    Button::new("rest-body-clear")
                                        .xsmall()
                                        .ghost()
                                        .icon(Icon::new(IconName::Delete).size(px(14.)))
                                        .tooltip(tr("Clear request body"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.clear_rest_body(window, cx);
                                        })),
                                )
                                .child(
                                    Button::new("rest-body-prettify")
                                        .xsmall()
                                        .ghost()
                                        .disabled(content_type != Some("JSON"))
                                        .tooltip(if content_type == Some("JSON") {
                                            "Format JSON body"
                                        } else {
                                            "Prettify is available for JSON bodies"
                                        })
                                        .icon(Icon::new(IconName::Replace).size(px(14.)))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.prettify_rest_body(window, cx);
                                        })),
                                ),
                        ),
                    )
                    .when(content_type == Some("File"), |this| this.child(
                        div().px_2().py_1().text_xs().child(self.rest_file_status(cx))
                    ))
                    .child(
                        self.render_editor_box(
                            cx,
                            "Body editor",
                            v_flex()
                                .flex_1()
                                .min_h_0()
                                .child(Editor::new(&self.rest.body_input).h_full()),
                        ),
                    )
                    .into_any_element()
            })
            .into_any_element()
    }

    pub(super) fn render_headers_tab(&self, cx: &Context<Self>) -> impl IntoElement {
        let active_count = self
            .active_request()
            .headers
            .iter()
            .filter(|item| {
                item.enabled && (!item.key.trim().is_empty() || !item.value.trim().is_empty())
            })
            .count();
        self.render_rest_key_value_panel(
            KeyValueKind::Headers,
            "Header List",
            &self.rest.headers_editor.rows,
            active_count,
            cx,
        )
    }

    pub(super) fn render_variables_tab(&self, cx: &Context<Self>) -> impl IntoElement {
        let active_count = self
            .rest
            .request_variables
            .get(&self.rest.active_request_id)
            .map(|rows| {
                rows.iter()
                    .filter(|item| {
                        item.enabled
                            && (!item.key.trim().is_empty() || !item.value.trim().is_empty())
                    })
                    .count()
            })
            .unwrap_or_default();
        self.render_rest_key_value_panel(
            KeyValueKind::Variables,
            "Request Variables",
            &self.rest.variables_editor.rows,
            active_count,
            cx,
        )
    }

    pub(in crate::gui::views::app_view) fn render_rest_key_value_panel(
        &self,
        kind: KeyValueKind,
        title: &str,
        rows: &[KeyValueEditorRow],
        active_count: usize,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let bulk_mode = match kind {
            KeyValueKind::Params => self.rest.params_bulk_mode,
            KeyValueKind::Headers => self.rest.headers_bulk_mode,
            KeyValueKind::BodyForm => self.rest.body_form_bulk_mode,
            KeyValueKind::Variables => self.rest.variables_bulk_mode,
            KeyValueKind::GraphqlHeaders => false,
        };
        let bulk_soft_wrap = match kind {
            KeyValueKind::Params => self.rest.params_bulk_soft_wrap,
            KeyValueKind::Headers => self.rest.headers_bulk_soft_wrap,
            KeyValueKind::BodyForm => self.rest.body_form_bulk_soft_wrap,
            KeyValueKind::Variables => self.rest.variables_bulk_soft_wrap,
            KeyValueKind::GraphqlHeaders => false,
        };
        let bulk_input = match kind {
            KeyValueKind::Params => &self.rest.params_bulk_input,
            KeyValueKind::Headers => &self.rest.headers_bulk_input,
            KeyValueKind::BodyForm => &self.rest.body_form_bulk_input,
            KeyValueKind::Variables => &self.rest.variables_bulk_input,
            KeyValueKind::GraphqlHeaders => &self.rest.params_bulk_input,
        };
        v_flex()
            .flex_1()
            .min_h_0()
            .gap_2()
            .child(
                self.render_section_header(
                    cx,
                    title,
                    h_flex()
                        .gap_1()
                        .child(
                            Button::new(("rest-kv-docs", kind as usize))
                                .xsmall()
                                .ghost()
                                .icon(Icon::new(IconName::BookOpen).size(px(14.)))
                                .tooltip(tr("Open REST request documentation"))
                                .accessibility_label(tr("Open REST request documentation"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.open_rest_docs(cx);
                                })),
                        )
                        .child(
                            Button::new(("rest-kv-clear", kind as usize))
                                .xsmall()
                                .ghost()
                                .icon(Icon::new(IconName::Delete).size(px(14.)))
                                .disabled(rows.is_empty())
                                .tooltip(tr("Clear {title}").replace("{title}", tr(title)))
                                .accessibility_label(tr("Clear {title}").replace("{title}", tr(title)))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.clear_key_value_editor_rows(kind, cx);
                                })),
                        )
                        .child(
                            Button::new(("rest-kv-wrap", kind as usize))
                                .xsmall()
                                .ghost()
                                .selected(bulk_soft_wrap)
                                .disabled(!bulk_mode)
                                .icon(Icon::new(IconName::Maximize).size(px(14.)))
                                .tooltip(tr("Toggle bulk editor line wrap"))
                                .accessibility_label(tr("Toggle bulk editor line wrap"))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.toggle_rest_bulk_soft_wrap(kind, window, cx);
                                })),
                        )
                        .child(
                            Button::new(("rest-kv-bulk", kind as usize))
                                .xsmall()
                                .ghost()
                                .selected(bulk_mode)
                                .icon(Icon::new(IconName::Replace).size(px(14.)))
                                .tooltip(tr("Toggle bulk editing"))
                                .accessibility_label(if bulk_mode { tr("Edit {title} as rows").replace("{title}", tr(title)) } else { tr("Edit {title} in bulk").replace("{title}", tr(title)) })
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.toggle_rest_bulk_mode(kind, window, cx);
                                })),
                        )
                        .child(self.request_table_actions(kind, bulk_mode, cx))
                        .child(
                            Button::new(("rest-kv-add", kind as usize))
                                .xsmall()
                                .ghost()
                                .disabled(bulk_mode)
                                .icon(Icon::new(IconName::Plus).size(px(14.)))
                                .tooltip(tr("Add to {title}").replace("{title}", tr(title)))
                                .accessibility_label(tr("Add to {title}").replace("{title}", tr(title)))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.append_key_value_row(kind, window, cx);
                                })),
                        ),
                ),
            )
            .child(if bulk_mode {
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .child(self.render_editor_box(cx, "Bulk edit", Editor::new(bulk_input).h_full()))
                    .into_any_element()
            } else if rest_request_options_show_empty_state(active_count, rows.len()) {
                centered_content(
                    ("rest-options-empty", kind as usize),
                    self.render_empty_state_content(
                        cx,
                        &format!("No {} yet", title.to_ascii_lowercase()),
                        "Add a new entry to start editing this request option list.",
                    )
                    .child(
                        Button::new(("rest-kv-empty-add", kind as usize))
                            .with_variant(ButtonVariant::Primary)
                            .label(tr("Add new"))
                            .icon(Icon::new(IconName::Plus).size(px(12.)))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.append_key_value_row(kind, window, cx);
                            })),
                    ),
                )
                .into_any_element()
            } else {
                super::super::ui_layout::tracked_scroll_viewport(
                    ("rest-key-value-scroll", kind as usize),
                    self.rest.row_scroll.handle(&self.rest.active_request_id, kind),
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .flex_shrink_0()
                        .gap_2()
                        .child(
                            h_flex()
                                .px_2()
                                .py_1()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(div().w(px(24.)))
                                .child(div().w(px(200.)).child(tr("Key")))
                                .child(div().flex_1().min_w(px(180.)).child(tr("Value")))
                                .child(div().w(px(200.)).child(tr("Description")))
                                .child(div().w(px(24.))),
                        )
                        .children(rows.iter().enumerate().map(|(ix, row)| {
                            super::super::input_rows::key_value_row(
                                ("request-row", kind as usize * 1000 + ix),
                                row,
                                true,
                                cx.listener(move |this, checked: &bool, _, cx| {
                                    this.set_key_value_row_enabled(kind, ix, *checked, cx);
                                }),
                                cx.listener(move |this, _, _, cx| {
                                    this.remove_key_value_row(kind, ix, cx);
                                }),
                            )
                        })),
                )
                .into_any_element()
            })
    }

    pub(super) fn render_auth_tab(&self, cx: &Context<Self>) -> impl IntoElement {
        let auth_kind = rest_auth_kind_from_select_value(
            self.rest
                .auth_type_select
                .read(cx)
                .selected_value()
                .copied(),
        );

        v_flex()
            .flex_1()
            .w_full()
            .min_w_0()
            .min_h_0()
            .child(
                self.render_section_header(
                    cx,
                    "Authorization Type",
                    h_flex()
                        .gap_1()
                        .items_center()
                        .when(matches!(auth_kind, RestAuthKind::Basic | RestAuthKind::Bearer), |row| row.child(self.reference_toggle("rest-auth-reference", "Reference", cx)))
                        .child(
                            div()
                                .w(px(180.))
                                .child(Select::new(&self.rest.auth_type_select).xsmall()),
                        )
                        .child(
                            Button::new("auth-help")
                                .xsmall()
                                .ghost()
                                .icon(Icon::new(IconName::ExternalLink).size(px(14.)))
                                .tooltip(tr("Open REST authorization documentation"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.open_rest_authorization_docs(cx);
                                })),
                        )
                        .child(
                            Button::new("auth-trash")
                                .xsmall()
                                .ghost()
                                .icon(Icon::new(IconName::Delete).size(px(14.)))
                                .tooltip(tr("Clear request authorization"))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.clear_rest_authorization(window, cx);
                                })),
                        ),
                ),
            )
            .child(match auth_kind {
                RestAuthKind::OAuth => self.render_oauth_auth(cx).into_any_element(),
                RestAuthKind::ApiKey => self.render_api_key_auth(cx).into_any_element(),
                RestAuthKind::Basic => h_flex()
                    .gap(WORKSPACE_GAP)
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .items_start()
                    .overflow_hidden()
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .min_h_0()
                            .h_full()
                            .overflow_y_scrollbar()
                            .child(self.render_fill_box(
                                cx,
                                "Credentials",
                                v_flex()
                                    .gap(WORKSPACE_GAP)
                                    .child(
                                        div()
                                            .text_sm()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(tr("Basic auth generates an Authorization header on send.")),
                                    )
                                    .child(credential_policy::saved_literal_hint())
                                    .child(
                                        h_flex()
                                            .gap(WORKSPACE_GAP)
                                            .items_center()
                                            .child(
                                                v_flex()
                                                    .gap_1()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .child(div().text_xs().text_color(cx.theme().muted_foreground).child(tr("Username")))
                                                    .child(
                                                        Input::new(&self.rest.auth_username_input)
                                                            .cleanable(true)
                                                            .w_full(),
                                                    ),
                                            )
                                            .child(
                                                v_flex()
                                                    .gap_1()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .child(div().text_xs().text_color(cx.theme().muted_foreground).child(tr("Password")))
                                                    .child(
                                                        Input::new(&self.rest.auth_password_input)
                                                            .cleanable(true)
                                                            .mask_toggle()
                                                            .w_full(),
                                                    ),
                                            ),
                                    ),
                            )),
                    )
                    .when(self.disclosures.is_open("rest-auth-reference"), |row| row.child(
                        v_flex()
                            .w(REST_AUTH_HELPER_WIDTH)
                            .min_w_0()
                            .flex_shrink_0()
                            .min_h_0()
                            .h_full()
                            .overflow_y_scrollbar()
                            .child(rest_auth_helper("Authorization: Basic <base64>", cx))))
                    .into_any_element(),
                RestAuthKind::Bearer => h_flex()
                    .gap(WORKSPACE_GAP)
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .items_start()
                    .overflow_hidden()
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .min_h_0()
                            .h_full()
                            .overflow_y_scrollbar()
                            .child(self.render_fill_box(
                                cx,
                                "Token",
                                v_flex()
                                    .gap(WORKSPACE_GAP)
                                    .child(
                                        div()
                                            .text_sm()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(tr("Bearer token generates an Authorization header on send.")),
                                    )
                                    .child(credential_policy::saved_literal_hint())
                                    .child(
                                        v_flex()
                                            .gap_1()
                                            .child(div().text_xs().text_color(cx.theme().muted_foreground).child(tr("Token")))
                                            .child(
                                                Input::new(&self.rest.auth_bearer_token_input)
                                                    .cleanable(true)
                                                    .w_full(),
                                            ),
                                    ),
                            )),
                    )
                    .when(self.disclosures.is_open("rest-auth-reference"), |row| row.child(
                        v_flex()
                            .w(REST_AUTH_HELPER_WIDTH)
                            .min_w_0()
                            .flex_shrink_0()
                            .min_h_0()
                            .h_full()
                            .overflow_y_scrollbar()
                            .child(rest_auth_helper("Authorization: Bearer <token>", cx))))
                    .into_any_element(),
                RestAuthKind::NoAuth => centered_content(
                    "rest-auth-empty",
                    self.render_empty_state_content(cx, "No authorization configured",
                        "Select an authorization type to apply credentials to this request.")
                        .child(Button::new("rest-auth-empty-docs")
                            .with_variant(ButtonVariant::Secondary)
                            .label(tr("Documentation"))
                            .icon(Icon::new(IconName::ExternalLink).size(px(12.)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.open_rest_authorization_docs(cx);
                            }))),
                ).into_any_element(),
            })
    }

    pub(super) fn render_pre_request_script_tab(&self, cx: &Context<Self>) -> impl IntoElement {
        self.render_script_editor(
            cx,
            "Pre-request Script",
            &self.rest.pre_request_script_input,
            RestScriptKind::PreRequest,
            self.rest.pre_request_soft_wrap,
            "Pre-request scripts are written in JavaScript and run before the request is sent.",
        )
    }

    pub(super) fn render_post_request_script_tab(&self, cx: &Context<Self>) -> impl IntoElement {
        self.render_script_editor(
            cx,
            "Post-request Script",
            &self.rest.post_request_script_input,
            RestScriptKind::PostRequest,
            self.rest.post_request_soft_wrap,
            "Post-request tests are written in JavaScript and run after the response is received.",
        )
    }

    fn render_script_editor(
        &self,
        cx: &Context<Self>,
        _title: &str,
        input: &gpui_kit::Entity<EditorState>,
        script_kind: RestScriptKind,
        soft_wrap: bool,
        help_text: &str,
    ) -> impl IntoElement {
        let snippets = rest_script_snippets(script_kind);
        v_flex()
            .flex_1()
            .min_h_0()
            .child(
                self.render_section_header(
                    cx,
                    match script_kind {
                        RestScriptKind::PreRequest => "JavaScript Code",
                        RestScriptKind::PostRequest => "JavaScript Code",
                    },
                    ui_layout::editor_actions()
                        .child(self.reference_toggle("rest-script-reference", "Reference", cx))
                        .child(
                            Button::new(("rest-script-open-docs", script_kind.id_suffix()))
                                .xsmall()
                                .ghost()
                                .icon(Icon::new(IconName::ExternalLink).size(px(14.)))
                                .tooltip(tr("Open script documentation"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.open_rest_script_docs(script_kind, cx);
                                })),
                        )
                        .child(
                            Button::new(("rest-script-clear", script_kind.id_suffix()))
                                .xsmall()
                                .ghost()
                                .icon(Icon::new(IconName::Delete).size(px(14.)))
                                .disabled(input.read(cx).value().is_empty())
                                .accessibility_label(tr("Clear script"))
                                .tooltip(tr("Clear script"))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.clear_rest_script(script_kind, window, cx);
                                })),
                        )
                        .child(
                            Button::new(("rest-script-wrap", script_kind.id_suffix()))
                                .xsmall()
                                .ghost()
                                .selected(soft_wrap)
                                .icon(Icon::new(IconName::Maximize).size(px(14.)))
                                .accessibility_label(tr("Toggle script line wrap"))
                                .tooltip(tr("Toggle script line wrap"))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.toggle_rest_script_soft_wrap(script_kind, window, cx);
                                })),
                        ),
                ),
            )
            .child(
                h_flex()
                    .items_start()
                    .min_w_0()
                    .overflow_hidden()
                    .flex_1()
                    .min_h_0()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().background)
                    .child(
                        v_flex()
                            .flex_1()
                            .h_full()
                            .min_w_0()
                            .min_h_0()
                            .overflow_hidden()
                            .child(self.render_editor_box(cx, "", Editor::new(input).h_full())),
                    )
                    .when(self.disclosures.is_open("rest-script-reference"), |row| row.child(
                        // The scroll wrapper needs a flex viewport, not a block-sized child.
                        v_flex()
                            .w(px(220.))
                            .min_w_0()
                            .flex_shrink_0()
                            .h_full()
                            .min_h_0()
                            .overflow_y_scrollbar()
                            .child(
                                self.render_fill_box(
                                    cx,
                                    "Reference",
                                    v_flex()
                                        .w_full()
                                        .min_w_0()
                                        .gap(WORKSPACE_GAP)
                                        .child(
                                            div()
                                                .w_full()
                                                .min_w_0()
                                                .whitespace_normal()
                                                .text_xs()
                                                .text_color(cx.theme().muted_foreground)
                                                .child(help_text.to_string()),
                                        )
                                        .child(
                                            Button::new((
                                                "rest-script-docs-link",
                                                script_kind.id_suffix(),
                                            ))
                                            .xsmall()
                                            .outline()
                                            .label(tr("Read documentation"))
                                            .icon(Icon::new(IconName::ExternalLink).size(px(12.)))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.open_rest_script_docs(script_kind, cx);
                                            })),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(gpui_kit::FontWeight::BOLD)
                                                .child(match script_kind {
                                                    RestScriptKind::PreRequest => "Snippets",
                                                    RestScriptKind::PostRequest => "Snippets",
                                                }),
                                        )
                                        .children(snippets.iter().enumerate().map(
                                            |(ix, snippet)| {
                                                Button::new((
                                                    "rest-script-snippet",
                                                    script_kind.id_suffix() * 100 + ix,
                                                ))
                                                .xsmall()
                                                .ghost()
                                                .w_full()
                                                .h_auto()
                                                .py_1()
                                                .tooltip(snippet.name)
                                                .child(
                                                    Label::new(snippet.name)
                                                        .w(px(170.))
                                                        .whitespace_normal()
                                                        .text_left()
                                                        .text_xs(),
                                                )
                                                .on_click(cx.listener({
                                                    let script = snippet.script.to_string();
                                                    move |this, _, window, cx| {
                                                        this.append_rest_script_snippet(
                                                            script_kind,
                                                            script.clone(),
                                                            window,
                                                            cx,
                                                        );
                                                    }
                                                }))
                                            },
                                        )),
                                ),
                            ))),
            )
    }
}
