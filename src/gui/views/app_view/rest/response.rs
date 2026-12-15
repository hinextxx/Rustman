use crate::gui::views::app_view::response_presentation::{response_text_view_id, ResponseBodyKind};
use super::*;
use crate::gui::views::app_view::common::format_tab_label;
use crate::gui::views::app_view::view_state::ViewResponse;
use gpui_kit::component::label::Label;
use gpui_kit::component::list::ListItem;
use gpui_kit::component::menu::{DropdownMenu, PopupMenuItem};
use gpui_kit::component::text::TextView;
use gpui_kit::component::table::DataTable;
use gpui_kit::component::tag::Tag;

pub(in crate::gui::views::app_view) fn next_response_revision(
    revision: u64,
    previous: &ViewResponse,
    next: &ViewResponse,
) -> u64 {
    if previous == next { revision } else { revision.wrapping_add(1) }
}

fn has_response_data(response: &ViewResponse) -> bool {
    response.status_code > 0
        || !response.status_text.is_empty()
        || !response.raw_lines.is_empty()
        || !response.headers.is_empty()
        || response.image.is_some()
}

fn response_raw_text(response: &ViewResponse) -> String {
    if let Some(image) = &response.image {
        return format!(
            "Binary image response\nContent-Type: {}\nSize: {} bytes",
            image.mime_type,
            image.bytes.len()
        );
    }
    response.raw_lines.join("\n")
}

fn response_kind_tab_label(kind: ResponseBodyKind) -> &'static str {
    match kind {
        ResponseBodyKind::Html | ResponseBodyKind::Image => "Preview",
        ResponseBodyKind::Xml => "XML",
        ResponseBodyKind::Binary => "Bytes",
        ResponseBodyKind::Text => "Body",
        ResponseBodyKind::Empty | ResponseBodyKind::Json => "JSON",
    }
}

fn response_headers_text(response: &ViewResponse) -> String {
    response
        .headers
        .iter()
        .map(|(name, value)| format!("{name}: {value}"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn response_cookies_text(response: &ViewResponse) -> String {
    response
        .cookies
        .iter()
        .map(|(name, value)| format!("{name}: {value}"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn response_console_text(response: &ViewResponse) -> String {
    let mut sections = Vec::new();
    if let Some(output) = response
        .pre_request_console
        .as_deref()
        .filter(|output| !output.trim().is_empty())
    {
        sections.push(format!("Pre-request script\n{output}"));
    }
    if let Some(output) = response
        .post_request_console
        .as_deref()
        .filter(|output| !output.trim().is_empty())
    {
        sections.push(format!("Post-request script\n{output}"));
    }
    sections.join("\n\n")
}

fn response_console_section_count(response: &ViewResponse) -> usize {
    [
        response.pre_request_console.as_deref(),
        response.post_request_console.as_deref(),
    ]
    .into_iter()
    .flatten()
    .filter(|output| !output.trim().is_empty())
    .count()
}

fn response_test_summary(response: &ViewResponse) -> (usize, usize) {
    let passed = response
        .test_results
        .iter()
        .filter(|result| result.passed)
        .count();
    (passed, response.test_results.len().saturating_sub(passed))
}

pub(crate) fn response_test_results_json(response: &ViewResponse) -> String {
    let (passed, failed) = response_test_summary(response);
    let tests = response
        .test_results
        .iter()
        .map(|result| {
            serde_json::json!({
                "name": result.name,
                "passed": result.passed,
                "message": result.message,
            })
        })
        .collect::<Vec<_>>();
    serde_json::to_string_pretty(&serde_json::json!({
        "summary": {
            "total": response.test_results.len(),
            "passed": passed,
            "failed": failed,
        },
        "tests": tests,
    }))
    .expect("REST test result values are serializable")
}

pub(crate) fn response_test_results_file_name(stamp: &str) -> String {
    format!("rustman-test-results-{stamp}.json")
}

pub(crate) fn response_export_bytes(response: &ViewResponse) -> Vec<u8> {
    response
        .image
        .as_ref()
        .map(|image| image.bytes.clone())
        .unwrap_or_else(|| response_raw_text(response).into_bytes())
}

pub(in crate::gui::views::app_view) fn rest_response_docs_url() -> &'static str {
    "https://docs.hoppscotch.io/documentation/features/rest-api-testing#response"
}

pub(crate) fn response_file_extension(response: &ViewResponse) -> &'static str {
    let content_type = response
        .headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("content-type"))
        .map(|(_, value)| value.to_ascii_lowercase());

    match content_type.as_deref() {
        Some(value) if value.contains("json") => "json",
        Some(value) if value.contains("html") => "html",
        Some(value) if value.contains("xml") => "xml",
        Some(value) if value.contains("png") => "png",
        Some(value) if value.contains("jpeg") || value.contains("jpg") => "jpg",
        Some(value) if value.contains("webp") => "webp",
        Some(value) if value.contains("gif") => "gif",
        Some(value) if value.contains("svg") => "svg",
        Some(value) if value.contains("bmp") => "bmp",
        Some(value) if value.contains("tiff") => "tiff",
        _ => "txt",
    }
}

pub(crate) fn response_saved_file_name(extension: &str) -> String {
    format!("rustman-response-latest.{extension}")
}

pub(crate) fn response_download_file_name(stamp: &str, extension: &str) -> String {
    format!("rustman-response-{stamp}.{extension}")
}

impl RustmanAppView {
    pub(crate) fn render_response_area(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pending = self.active_request().is_pending;
        let empty_response = ViewResponse::default();
        let response = if pending { &empty_response } else { &self.view.response };
        let primary_tab_label = response_kind_tab_label(if pending { ResponseBodyKind::Empty } else { self.rest.response_presentation.kind });
        let headers_label = format_tab_label("Headers", response.headers.len(), false);
        let cookies_label = format_tab_label("Cookies", response.cookies.len(), false);
        let console_label = format_tab_label(
            "Console",
            response_console_section_count(response),
            false,
        );
        let tests_label = format_tab_label(
            "Test Results",
            response.test_results.len(),
            response.test_results.iter().any(|result| !result.passed),
        );
        let has_response = has_response_data(response);
        v_flex()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .border_t_1()
            .border_color(cx.theme().border)
            // Status Bar
            .child(
                ui_layout::status_strip(cx)
                    .child(if has_response {
                        h_flex()
                            .gap_1()
                            .child(tr("Status:"))
                            .child({
                                let label = if response.status_code > 0 {
                                    format!("{} - {}", response.status_code, response.status_text)
                                } else {
                                    response.status_text.clone()
                                };
                                div()
                                    .text_color(super::super::ui_layout::response_status_color(
                                        response.status_code, &response.status_text, cx,
                                    ))
                                    .child(label)
                            })
                            .into_any_element()
                    } else {
                        h_flex()
                            .gap_1()
                            .child(tr("Status:"))
                            .child(
                                div()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(if pending { tr("Sending request...") } else { tr("No response yet") }),
                            )
                            .into_any_element()
                    })
                    .child(
                        h_flex()
                            .gap_1()
                            .child(tr("Time:"))
                            .child(
                                div()
                                    .text_color(if has_response {
                                        cx.theme().green
                                    } else {
                                        cx.theme().muted_foreground
                                    })
                                    .child(if has_response {
                                        format!("{} ms", response.time_ms)
                                    } else {
                                        "--".to_string()
                                    }),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_1()
                            .child(tr("Size:"))
                            .child(
                                div()
                                    .text_color(if has_response {
                                        cx.theme().green
                                    } else {
                                        cx.theme().muted_foreground
                                    })
                                    .child(if has_response {
                                        format!("{:.2} KB", response.size_kb)
                                    } else {
                                        "--".to_string()
                                    }),
                            ),
                    )
                    .child(div().flex_1())
                    .child(self.response_captures_button(response_inspection::ResponseTarget::Rest, cx)),
            )
            // Response Tabs
            .child(
                div()
                    .flex_shrink_0()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().tab_bar)
                    .child(
                        self.workspace_tabs("response-tabs", self.rest.response_pane_tab as usize)
                            .bg(cx.theme().tab_bar)
                            .on_click(cx.listener(|this, ix: &usize, _, cx| {
                                this.set_response_pane_tab(RestResponsePaneTab::from_index(*ix), cx);
                            }))
                            .child(Tab::new().label(tr(primary_tab_label)))
                            .child(Tab::new().label(tr("Raw")))
                            .child(Tab::new().label(headers_label))
                            .child(Tab::new().label(tests_label))
                            .child(Tab::new().label(cookies_label))
                            .child(Tab::new().label(console_label)),
                    ),
            )
            // Response Body Content
            .child(
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .bg(cx.theme().background)
                    .child(if pending {
                        self.render_response_empty_state(
                            cx,
                            "Sending request",
                            "Waiting for the complete response. Use Cancel to stop.",
                        )
                    } else { match self.rest.response_pane_tab {
                        RestResponsePaneTab::Json => self.render_response_json(window, cx).into_any_element(),
                        RestResponsePaneTab::Raw => self.render_response_raw(window, cx).into_any_element(),
                        RestResponsePaneTab::Headers => self.render_response_headers(cx).into_any_element(),
                        RestResponsePaneTab::TestResults => self.render_response_tests(cx).into_any_element(),
                        RestResponsePaneTab::Cookies => self.render_response_cookies(cx).into_any_element(),
                        RestResponsePaneTab::Console => self.render_response_console(window, cx).into_any_element(),
                    }}),
            )
    }

    pub(super) fn render_response_json(&self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(notice) = &self.view.response.retention_notice {
            return self.render_response_empty_state(cx, "Response not retained", notice);
        }
        if !has_response_data(&self.view.response) {
            return self.render_response_empty_state(
                cx,
                "No response received",
                "Send the request to inspect the JSON response body.",
            );
        }

        let response = &self.view.response;
        let presentation = &self.rest.response_presentation;
        let body_kind = presentation.kind;
        let clear_view = cx.entity().clone();
        let clear_request_id = self.rest.active_request_id.clone();
        let content = if let Some(found) = self.render_response_match(response_inspection::ResponseTarget::Rest, cx) { found } else { match body_kind {
            ResponseBodyKind::Image => {
                let Some(image) = &response.image else {
                    return self.render_response_empty_state(
                        cx,
                        "Image unavailable",
                        "The response did not include decodable image data.",
                    );
                };
                let mime_type = image.mime_type.split(';').next().unwrap_or(&image.mime_type).trim();
                let Some(format) = gpui_kit::ImageFormat::from_mime_type(mime_type) else {
                    return self.render_response_empty_state(
                        cx,
                        "Unsupported image format",
                        "Use Download to inspect this image outside Rustman.",
                    );
                };
                let source = std::sync::Arc::new(gpui_kit::Image::from_bytes(
                    format,
                    image.bytes.clone(),
                ));
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .items_center()
                    .justify_center()
                    .p(PANEL_PADDING)
                    .overflow_y_scrollbar()
                    .child(img(source).max_w_full().max_h_full())
                    .into_any_element()
            }
            ResponseBodyKind::Html => v_flex()
                .flex_1()
                .min_h_0()
                .child(
                    TextView::html(
                        response_text_view_id("response-html", self.rest.response_revision),
                        presentation.primary.clone())
                    .scrollable(true)
                    .selectable(true),
                )
                .into_any_element(),
            _ => {
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .child(
                        TextView::markdown(
                            response_text_view_id("response-primary", self.rest.response_revision),
                            presentation.primary.clone())
                        .scrollable(true)
                        .selectable(true),
                    )
                    .into_any_element()
            }
        }};

        v_flex()
            .h_full()
            .min_h_0()
            .child(
                self.render_section_header(
                    cx,
                    "Response Body",
                    h_flex()
                        .gap_1()
                        .child(
                            Button::new("response-primary-download")
                                .xsmall()
                                .ghost()
                                .tooltip(tr("Download response"))
                                .accessibility_label(tr("Download full retained response"))
                                .icon(Icon::new(IconName::ArrowDown).size(px(14.)))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let response = this.view.response.clone();
                                    this.download_rest_response(&response, cx);
                                })),
                        )
                        .child(
                            Button::new("response-primary-save")
                                .xsmall()
                                .ghost()
                                .tooltip(tr("Save response copy"))
                                .accessibility_label(tr("Save full retained response copy"))
                                .icon(Icon::new(IconName::File).size(px(14.)))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let response = this.view.response.clone();
                                    this.save_rest_response(&response, cx);
                                })),
                        )
                        .child(
                            Button::new("response-primary-copy")
                                .xsmall()
                                .ghost()
                                .tooltip(if self.rest.binary_response.is_some() { tr("Copy displayed hex preview") } else { tr("Copy response") })
                                .accessibility_label(if self.rest.binary_response.is_some() { tr("Copy displayed hex preview") } else { tr("Copy retained response") })
                                .icon(Icon::new(IconName::Copy).size(px(14.)))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let text = response_raw_text(&this.view.response);
                                    this.copy_rest_response_text(text, cx);
                                })),
                        )
                        .child(
                            Button::new("response-primary-more")
                                .xsmall()
                                .ghost()
                                .accessibility_label(tr("Response actions"))
                                .icon(Icon::new(IconName::Ellipsis).size(px(14.)))
                                .dropdown_menu_with_anchor(Anchor::TopRight, workspace_menu(self.focus_handle.clone(), move |menu, _, _| {
                                    let view = clear_view.clone();
                                    let request_id = clear_request_id.clone();
                                    menu.item(
                                        PopupMenuItem::new(tr("Clear response"))
                                            .icon(IconName::Delete)
                                            .on_click(move |_, _, cx| {
                                                view.update(cx, |this, cx| {
                                                    this.clear_rest_response(
                                                        request_id.clone(),
                                                        cx,
                                                    );
                                                });
                                            }),
                                    )
                                })),
                        ),
                ),
            )
            .child(self.render_response_search_bar(response_inspection::ResponseTarget::Rest, cx))
            .when(self.rest.binary_response.is_some(), |this| this.child(Self::binary_preview_notice(cx)))
            .when(self.rest.binary_response.is_none() && presentation.limited && !self.response_search_active(response_inspection::ResponseTarget::Rest), |this| this.child(Self::response_preview_notice(cx)))
            .child(v_flex().flex_1().min_h_0().p(PANEL_PADDING).child(content))
            .into_any_element()
    }

    pub(super) fn render_response_raw(&self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(notice) = self.view.response.retention_notice {
            return self.render_response_empty_state(cx, "Response not retained", notice);
        }
        if !has_response_data(&self.view.response) {
            return self.render_response_empty_state(
                cx,
                "No response received",
                "Send the request to inspect the raw response body.",
            );
        }

        let presentation = &self.rest.response_presentation;
        let clear_view = cx.entity().clone();
        let clear_request_id = self.rest.active_request_id.clone();
        v_flex()
            .h_full()
            .min_h_0()
            .child(
                self.render_section_header(
                    cx,
                    "Response Body",
                    h_flex()
                        .gap_1()
                        .child(
                            Button::new("r-download")
                                .xsmall()
                                .ghost()
                                .icon(Icon::new(IconName::ArrowDown).size(px(14.)))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let response = this.view.response.clone();
                                    this.download_rest_response(&response, cx);
                                })),
                        )
                        .child(
                            Button::new("r-save")
                                .xsmall()
                                .ghost()
                                .tooltip(tr("Save response copy"))
                                .icon(Icon::new(IconName::File).size(px(14.)))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let response = this.view.response.clone();
                                    this.save_rest_response(&response, cx);
                                })),
                        )
                        .child(
                            Button::new("r-copy")
                                .xsmall()
                                .ghost()
                                .icon(Icon::new(IconName::Copy).size(px(14.)))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let text = response_raw_text(&this.view.response);
                                    this.copy_rest_response_text(text, cx);
                                })),
                        )
                        .child(
                            Button::new("response-raw-more")
                                .xsmall()
                                .ghost()
                                .icon(Icon::new(IconName::Ellipsis).size(px(14.)))
                                .dropdown_menu_with_anchor(Anchor::TopRight, workspace_menu(self.focus_handle.clone(), move |menu, _, _| {
                                    let view = clear_view.clone();
                                    let request_id = clear_request_id.clone();
                                    menu.item(
                                        PopupMenuItem::new(tr("Clear response"))
                                            .icon(IconName::Delete)
                                            .on_click(move |_, _, cx| {
                                                view.update(cx, |this, cx| {
                                                    this.clear_rest_response(
                                                        request_id.clone(),
                                                        cx,
                                                    );
                                                });
                                            }),
                                    )
                                })),
                        ),
                ),
            )
            .child(self.render_response_search_bar(response_inspection::ResponseTarget::Rest, cx))
            .when(self.rest.binary_response.is_some(), |this| this.child(Self::binary_preview_notice(cx)))
            .when(self.rest.binary_response.is_none() && presentation.limited && !self.response_search_active(response_inspection::ResponseTarget::Rest), |this| this.child(Self::response_preview_notice(cx)))
            .child(
                v_flex()
                    .flex_1()
                    .p(PANEL_PADDING)
                    .min_h_0()
                    .child(
                        if let Some(found) = self.render_response_match(response_inspection::ResponseTarget::Rest, cx) { found } else {
                        TextView::markdown(
                            response_text_view_id("response-raw", self.rest.response_revision),
                            presentation.raw.clone())
                        .scrollable(true)
                        .selectable(true).into_any_element() },
                    ),
            )
            .into_any_element()
    }

    pub(super) fn render_response_headers(&self, cx: &Context<Self>) -> impl IntoElement {
        if self.view.response.headers.is_empty() {
            return self.render_response_empty_state(
                cx,
                "No response headers",
                "Run the request to inspect response headers here.",
            );
        }

        v_flex()
            .h_full()
            .min_h_0()
            .child(
                self.render_section_header(
                    cx,
                    "Header List",
                    Button::new("h-copy-all")
                        .xsmall()
                        .ghost()
                        .icon(Icon::new(IconName::Copy).size(px(14.)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let text = response_headers_text(&this.view.response);
                            this.copy_rest_response_text(text, cx);
                        })),
                ),
            )
            .child(self.render_response_filter(response_inspection::ResponseTarget::Rest, false, cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .child(DataTable::new(&self.rest.response_headers_table).bordered(true).stripe(false)),
            )
            .into_any_element()
    }

    pub(super) fn render_response_tests(&self, cx: &Context<Self>) -> impl IntoElement {
        if self.view.response.test_results.is_empty() {
            return self.render_response_empty_state(
                cx,
                "No test results",
                "Add pw.test assertions to the post-request script.",
            );
        }

        let (passed, failed) = response_test_summary(&self.view.response);
        let results_for_download = self.view.response.clone();
        let results_json = response_test_results_json(&self.view.response);
        v_flex()
            .size_full()
            .min_h_0()
            .child(
                self.render_section_header(
                    cx,
                    "Post-request Tests",
                    h_flex()
                        .gap_2()
                        .child(Tag::success().small().child(format!("{passed} passed")))
                        .when(failed > 0, |this| {
                            this.child(Tag::danger().small().child(format!("{failed} failed")))
                        })
                        .child(
                            Button::new("rest-test-results-copy")
                                .xsmall()
                                .ghost()
                                .tooltip(tr("Copy test results"))
                                .icon(Icon::new(IconName::Copy).size(px(14.)))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.copy_rest_response_text(results_json.clone(), cx);
                                })),
                        )
                        .child(
                            Button::new("rest-test-results-download")
                                .xsmall()
                                .ghost()
                                .tooltip(tr("Download test results"))
                                .icon(Icon::new(IconName::ArrowDown).size(px(14.)))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.download_rest_test_results(&results_for_download, cx);
                                })),
                        ),
                ),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .p_2()
                    .gap_1()
                    .children(self.view.response.test_results.iter().enumerate().map(
                        |(index, result)| {
                            let color = if result.passed {
                                cx.theme().success
                            } else {
                                cx.theme().danger
                            };
                            let icon = if result.passed {
                                IconName::CircleCheck
                            } else {
                                IconName::CircleX
                            };
                            ListItem::new(("rest-response-test", index))
                                .w_full()
                                .px_3()
                                .py_2()
                                .child(
                                    h_flex()
                                        .w_full()
                                        .min_w_0()
                                        .items_start()
                                        .gap(WORKSPACE_GAP)
                                        .child(Icon::new(icon).size(px(15.)).text_color(color))
                                        .child(
                                            v_flex()
                                                .flex_1()
                                                .min_w_0()
                                                .gap_1()
                                                .child(
                                                    Label::new(result.name.clone())
                                                        .text_sm()
                                                        .font_weight(gpui_kit::FontWeight::MEDIUM),
                                                )
                                                .when_some(result.message.clone(), |this, message| {
                                                    this.child(
                                                        div()
                                                            .text_xs()
                                                            .text_color(cx.theme().muted_foreground)
                                                            .child(message),
                                                    )
                                                }),
                                        ),
                                )
                        },
                    )),
            )
            .into_any_element()
    }

    pub(super) fn render_response_cookies(&self, cx: &Context<Self>) -> impl IntoElement {
        if self.view.response.cookies.is_empty() {
            return self.render_response_empty_state(
                cx,
                "No response cookies",
                "Cookies returned by the server appear here.",
            );
        }

        v_flex()
            .h_full()
            .min_h_0()
            .child(
                self.render_section_header(
                    cx,
                    "Response Cookies",
                    Button::new("cookies-copy-all")
                        .xsmall()
                        .ghost()
                        .icon(Icon::new(IconName::Copy).size(px(14.)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let text = response_cookies_text(&this.view.response);
                            this.copy_rest_response_text(text, cx);
                        })),
                ),
            )
            .child(self.render_response_filter(response_inspection::ResponseTarget::Rest, true, cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .child(DataTable::new(&self.rest.response_cookies_table).bordered(true).stripe(false)),
            )
            .into_any_element()
    }

    pub(super) fn render_response_console(
        &self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let output = response_console_text(&self.view.response);
        if output.is_empty() {
            return self.render_response_empty_state(
                cx,
                "No script console output",
                "Use console.log in a pre-request or post-request script.",
            );
        }

        let preview = crate::gui::views::app_view::response_presentation::bounded_text(&output);
        let limited = preview.len() < output.len();
        let markdown = markdown_code_block("text", preview);
        v_flex()
            .h_full()
            .min_h_0()
            .p(PANEL_PADDING)
            .when(limited, |this| this.child(div().text_xs().child(tr("Console preview limited to 32 KiB / 400 lines."))))
            .child(
                TextView::markdown(
                    response_text_view_id("response-console", self.rest.response_revision),
                    markdown)
                .scrollable(true)
                .selectable(true),
            )
            .into_any_element()
    }

    fn render_response_empty_state(
        &self,
        cx: &Context<Self>,
        title: &'static str,
        subtitle: &'static str,
    ) -> AnyElement {
        centered_content(
            "rest-response-empty",
            self.render_empty_state_content(cx, title, subtitle)
            .child(
                Button::new("rest-response-empty-docs")
                    .xsmall()
                    .ghost()
                    .label(tr("Response documentation"))
                    .icon(Icon::new(IconName::ExternalLink).size(px(12.)))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.open_rest_response_docs(cx);
                    })),
            )
        )
        .into_any_element()
    }
}
