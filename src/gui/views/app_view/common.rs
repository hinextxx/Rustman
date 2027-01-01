use super::*;
use super::view_state::ViewKeyValue;
use gpui_kit::component::group_box::{GroupBox, GroupBoxVariants};
use gpui_kit::component::label::Label;
use gpui_kit::component::menu::{DropdownMenu, PopupMenuItem};
use gpui_kit::component::tag::Tag;
use gpui_kit::component::TitleBar;

pub(super) fn format_tab_label(title: &str, count: usize, indicator: bool) -> String {
    let title = tr(title);
    if count > 0 {
        format!("{title} ({count})")
    } else if indicator {
        format!("{title} *")
    } else {
        title.to_string()
    }
}

pub(super) fn has_non_empty_text(value: &str) -> bool {
    !value.trim().is_empty()
}

pub(super) const LOSSY_BULK_MESSAGE: &str =
    "Keep table editing: bulk conversion would lose disabled rows, descriptions, spacing or multiline cells";

pub(super) fn bulk_roundtrip_preserves_rows(
    original: &[KeyValueItem],
    restored: &[KeyValueItem],
    editors: &KeyValueEditorState,
    cx: &App,
) -> bool {
    original == restored
        && editors.rows.iter().all(|row| row.description_input.read(cx).value().is_empty())
}

pub(super) fn has_request_body_content(body: &ViewBody) -> bool {
    match body {
        ViewBody::None => false,
        ViewBody::Multipart(items) | ViewBody::Form(items) => count_enabled_rows(items) > 0,
        ViewBody::MultipartParts(parts) => parts.iter().any(|part| part.enabled),
        ViewBody::File(value)
        | ViewBody::Raw(value)
        | ViewBody::Json(value)
        | ViewBody::Xml(value)
        | ViewBody::Html(value)
        | ViewBody::Javascript(value) => has_non_empty_text(value),
    }
}

pub(super) fn count_enabled_rows(rows: &[ViewKeyValue]) -> usize {
    rows.iter()
        .filter(|row| row.enabled && (!row.key.trim().is_empty() || !row.value.trim().is_empty()))
        .count()
}

pub(super) fn file_operation_cancelled_message(action: &str) -> &'static str {
    match action {
        "save" => "Save cancelled",
        "download" => "Download cancelled",
        _ => "File operation cancelled",
    }
}

pub(super) fn default_dialog_directory() -> std::path::PathBuf {
    std::env::current_dir().unwrap_or_else(|_| std::env::temp_dir())
}

pub(super) fn file_operation_message(
    action: &str,
    subject: &str,
    path: &std::path::Path,
    error: Option<&str>,
) -> String {
    match error {
        Some(error) => format!("Could not {action} {subject}: {error}"),
        None => {
            let completed_action = match action {
                "save" => "Saved",
                "download" => "Downloaded",
                _ => "Wrote",
            };
            format!("{completed_action} {subject} to {}", path.display())
        }
    }
}

impl RustmanAppView {
    pub(super) fn queue_gui_intent(
        &mut self,
        intent: GuiIntent,
        cx: &mut Context<Self>,
    ) -> bool {
        self.queue_gui_intents([intent], cx)
    }

    pub(super) fn queue_gui_intents(
        &mut self,
        intents: impl IntoIterator<Item = GuiIntent>,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.command_admission_blocked || self.workspaces.frozen || self.workspaces.recovery {
            return false;
        }
        self.clear_local_status_error(cx);
        let mut intents = intents.into_iter().collect::<Vec<_>>();
        let clear_session = intents.iter().any(|intent| matches!(intent, GuiIntent::ClearAuthenticationSession));
        if intents.iter().any(|intent| matches!(intent,
            GuiIntent::ConfigureOAuth { .. } | GuiIntent::RefreshOAuth { .. }
            | GuiIntent::AcquireOAuth { .. } | GuiIntent::ConfigureApiKey { .. }
            | GuiIntent::ClearAuthenticationSession | GuiIntent::ClearSessionCredential { .. }
        )) {
            self.graphql.schema_lifecycle.invalidate();
            self.grpc.update(cx, |view, _| view.invalidate_schema());
        }
        if let Err(error) = self.tx.try_send_batch(&mut intents) {
            self.recover_command_admission(intents, error.message(), cx);
            return false;
        }
        if clear_session {
            let nats = self.nats.update(cx, |view, cx| view.clear_session_credentials(cx));
            let redis = self.redis.update(cx, |view, cx| view.clear_session_credentials(cx));
            if let Err(error) = nats.and(redis) {
                self.set_local_error_message(error, cx);
                return false;
            }
        }
        true
    }

    pub(super) fn clear_local_status_error(&mut self, cx: &mut Context<Self>) {
        if self.local_status_error.take().is_some() {
            cx.notify();
        }
    }

    pub(super) fn set_local_toast_message(
        &mut self,
        message: impl Into<String>,
        cx: &mut Context<Self>,
    ) {
        self.set_local_notification(message.into(), crate::gui::update::FeedbackSeverity::Info, cx);
    }

    pub(super) fn set_local_error_message(
        &mut self,
        message: impl Into<String>,
        cx: &mut Context<Self>,
    ) {
        let message = message.into();
        self.local_status_error = normalized_toast_message(&message);
        self.set_local_notification(message, crate::gui::update::FeedbackSeverity::Error, cx);
    }

    pub(super) fn show_action_feedback(&mut self, feedback: crate::gui::update::ActionFeedback, cx: &mut Context<Self>) {
        use crate::gui::update::FeedbackSeverity;
        let selected = feedback.request_id.as_deref().is_none_or(|id| self.snapshot.sidebar.selected_request_id.as_deref() == Some(id));
        if selected && matches!(feedback.severity, FeedbackSeverity::Error) {
            self.local_status_error = normalized_toast_message(&feedback.message);
        } else if selected && matches!(feedback.severity, FeedbackSeverity::Success) {
            self.local_status_error = None;
        }
        self.set_local_notification(feedback.message, feedback.severity, cx);
    }

    fn set_local_notification(
        &mut self,
        message: String,
        severity: crate::gui::update::FeedbackSeverity,
        cx: &mut Context<Self>,
    ) {
        let Some(message) = normalized_toast_message(&message) else {
            return;
        };
        self.notification_generation = self.notification_generation.wrapping_add(1);
        let generation = self.notification_generation;
        let notification = cx.new(move |_| {
            match severity {
                crate::gui::update::FeedbackSeverity::Error => Notification::error(message).w_full(),
                crate::gui::update::FeedbackSeverity::Success => Notification::success(message).w_full(),
                crate::gui::update::FeedbackSeverity::Warning => Notification::warning(message).w_full(),
                crate::gui::update::FeedbackSeverity::Info => Notification::info(message).w_full(),
            }
        });
        cx.subscribe(
            &notification,
            move |view, _, _: &DismissEvent, cx| {
                if view.notification_generation == generation {
                    view.notification = None;
                    cx.notify();
                }
            },
        )
        .detach();
        self.notification = Some(notification);
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(5)).await;
            let _ = this.update(cx, |view, cx| {
                if view.notification_generation == generation {
                    view.notification = None;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn prompt_write_bytes_file(
        &mut self,
        bytes: Vec<u8>,
        suggested_name: String,
        action: &'static str,
        subject: &'static str,
        cx: &mut Context<Self>,
    ) {
        let directory = default_dialog_directory();
        let picker = cx.prompt_for_new_path(&directory, Some(&suggested_name));

        cx.spawn(async move |this, cx| {
            let path = match picker.await {
                Ok(Ok(Some(path))) => path,
                Ok(Ok(None)) => {
                    let _ = this.update(cx, |this, cx| {
                        this.set_local_toast_message(
                            file_operation_cancelled_message(action),
                            cx,
                        );
                    });
                    return;
                }
                Ok(Err(error)) => {
                    let _ = this.update(cx, |this, cx| {
                        this.set_local_toast_message(
                            format!("Could not open file dialog: {error}"),
                            cx,
                        );
                    });
                    return;
                }
                Err(error) => {
                    let _ = this.update(cx, |this, cx| {
                        this.set_local_toast_message(
                            format!("File dialog closed unexpectedly: {error}"),
                            cx,
                        );
                    });
                    return;
                }
            };
            let write_path = path.clone();
            let result = cx
                .background_executor()
                .spawn(async move { crate::gui::export::write_export_bytes(&write_path, &bytes) })
                .await;
            let _ = this.update(cx, |this, cx| {
                let error = result.as_ref().err().map(ToString::to_string);
                this.set_local_toast_message(
                    file_operation_message(action, subject, &path, error.as_deref()),
                    cx,
                );
            });
        })
        .detach();
    }

    pub(super) fn environment_context(&self) -> crate::gui::environment::TemplateContext {
        if let Some(environment) = self.view.selected_environment()
            .and_then(|environment| self.snapshot.environment_documents.get(&environment.id)) {
            return crate::gui::environment::capture_environment(environment.value.entries.iter()
                .filter(|row| row.enabled).map(|row| (row.key.as_str(), row.value.as_str())));
        }
        crate::gui::environment::capture_environment(
            self.view
                .selected_environment()
                .into_iter()
                .flat_map(|environment| {
                    environment.values.iter()
                        .map(|value| (value.key.as_str(), value.value.as_str()))
                }),
        )
    }

    pub(super) fn resolve_environment_template(&self, input: &str) -> String {
        self.environment_context()
            .resolve_partial(input)
            .unwrap_or_else(|_| input.to_string())
    }

    pub(super) fn resolve_environment_value_for_action(
        &mut self,
        input: &str,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        match self.environment_context().resolve(input) {
            Ok(value) => Some(value),
            Err(error) => {
                self.set_local_error_message(error.to_string(), cx);
                None
            }
        }
    }

    pub(super) fn render_module_body(&self, cx: &Context<Self>, content: impl IntoElement) -> impl IntoElement {
        v_flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .p(PANEL_PADDING)
            .gap(WORKSPACE_GAP)
            .bg(cx.theme().background)
            .child(content)
    }

    pub(super) fn render_card(&self, cx: &Context<Self>, content: impl IntoElement) -> impl IntoElement {
        v_flex()
            .flex_1()
            .min_h_0()
            .rounded(cx.theme().radius_lg)
            .overflow_hidden()
            .border_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().background)
            .child(content)
    }

    pub(super) fn render_toolbar_card(&self, cx: &Context<Self>, content: impl IntoElement) -> impl IntoElement {
        h_flex()
            .w_full()
            .flex_shrink_0()
            .p(PANEL_PADDING)
            .gap(WORKSPACE_GAP)
            .items_center()
            .bg(cx.theme().secondary)
            .border_1()
            .border_color(cx.theme().border)
            .rounded(cx.theme().radius)
            .child(div().flex_1().min_w_0().child(content))
    }

    // GPUI Kit derives label IDs from the caller. Preserve each panel's call site.
    #[track_caller]
    pub(super) fn render_section_title(&self, cx: &Context<Self>, title: &str) -> Label {
        Label::new(tr(title).to_string())
            .text_sm()
            .text_color(cx.theme().foreground)
            .font_weight(gpui_kit::FontWeight::BOLD)
    }

    #[track_caller]
    pub(super) fn render_box_title(&self, cx: &Context<Self>, title: &str) -> Label {
        Label::new(tr(title).to_string())
            .text_xs()
            .text_color(cx.theme().muted_foreground)
    }

    #[track_caller]
    pub(super) fn render_section_header(
        &self,
        cx: &Context<Self>,
        title: &str,
        actions: impl IntoElement,
    ) -> impl IntoElement {
        h_flex()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(WORKSPACE_GAP)
            .px(PANEL_PADDING)
            .py_2()
            .bg(cx.theme().secondary)
            .rounded(cx.theme().radius)
            .border_b_1()
            .border_color(cx.theme().border)
            .child(self.render_section_title(cx, title).flex_shrink_0())
            .child(actions)
    }

    pub(super) fn render_fill_box(
        &self,
        cx: &Context<Self>,
        title: &str,
        content: impl IntoElement,
    ) -> impl IntoElement {
        GroupBox::new()
            .fill()
            .gap(WORKSPACE_GAP)
            .content_style(StyleRefinement::default().p(PANEL_PADDING).gap(WORKSPACE_GAP))
            .title(self.render_box_title(cx, title))
            .child(content)
    }

    pub(super) fn render_editor_box(
        &self,
        cx: &Context<Self>,
        title: &str,
        content: impl IntoElement,
    ) -> impl IntoElement {
        // GroupBox's footer slot is intrinsically sized. Editors need a flex viewport.
        v_flex()
            .w_full()
            .min_w_0()
            .flex_1()
            .h_full()
            .min_h_0()
            .overflow_hidden()
            .gap(WORKSPACE_GAP)
            .when(!title.is_empty(), |this| {
                this.child(self.render_box_title(cx, title).flex_shrink_0())
            })
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .overflow_hidden()
                    .p(PANEL_PADDING)
                    .gap(WORKSPACE_GAP)
                    .bg(cx.theme().tokens.group_box)
                    .text_color(cx.theme().group_box_foreground)
                    .rounded(cx.theme().radius)
                    .child(content),
            )
    }

    pub(super) fn render_panel_header(&self, cx: &Context<Self>, title: &str) -> impl IntoElement {
        div()
            .h(ui_layout::FORM_CONTROL_HEIGHT)
            .flex()
            .items_center()
            .px(PANEL_PADDING)
            .border_b_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().background)
            .child(
                Label::new(format!("{} > {}", self.view.workspace_name, tr(title)))
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
            )
    }

    pub(super) fn render_search_bar(
        &self,
        input: &gpui_kit::Entity<gpui_kit::component::input::InputState>,
    ) -> impl IntoElement {
        gpui_kit::component::input::Input::new(input)
            .prefix(Icon::new(IconName::Search).size(px(12.)))
            .cleanable(true)
    }

    #[track_caller]
    pub(super) fn render_empty_state(
        &self, cx: &Context<Self>, title: &str, subtitle: &str,
    ) -> impl IntoElement {
        centered_content(
            ElementId::Name(format!("empty-{title}").into()),
            self.render_empty_state_content(cx, title, subtitle),
        )
    }

    pub(super) fn render_empty_state_content(
        &self, cx: &Context<Self>, title: &str, subtitle: &str,
    ) -> Div {
        ui_layout::empty_state_content(cx, title, subtitle)
    }

    pub(super) fn render_collections_empty_state(&self, cx: &Context<Self>) -> impl IntoElement {
        let create_view = cx.entity().clone();
        let import_view = cx.entity().clone();
        centered_content(
            "render_collections_empty_state",
            self.render_empty_state_content(cx, "Collections are empty", "Import or create a collection")
                .child(h_flex()
                                    .gap_2()
                                    .child(
                                        Button::new("collections-empty-import")
                                            .label(tr("Import"))
                                            .with_variant(ButtonVariant::Primary)
                                            .dropdown_menu_with_anchor(Anchor::BottomLeft, workspace_menu(self.focus_handle.clone(), move |menu, _, _| {
                                                let postman_view = import_view.clone();
                                                let openapi_view = import_view.clone();
                                                let har_view = import_view.clone();
                                                let curl_view = import_view.clone();
                                                menu.item(
                                                    PopupMenuItem::new(tr("Postman collection"))
                                                        .icon(IconName::FolderOpen)
                                                        .on_click(move |_, _, cx| {
                                                            postman_view.update(cx, |this, cx| {
                                                                this.prompt_for_import(
                                                                    GuiImportSource::PostmanCollection,
                                                                    cx,
                                                                );
                                                            });
                                                        }),
                                                )
                                                .item(
                                                    PopupMenuItem::new(tr("OpenAPI specification"))
                                                        .icon(IconName::File)
                                                        .on_click(move |_, _, cx| {
                                                            openapi_view.update(cx, |this, cx| {
                                                                this.prompt_for_import(
                                                                    GuiImportSource::OpenApi,
                                                                    cx,
                                                                );
                                                            });
                                                        }),
                                                )
                                                .item(PopupMenuItem::new(tr("HAR requests"))
                                                    .icon(IconName::File)
                                                    .on_click(move |_, _, cx| har_view.update(cx, |this, cx| this.prompt_for_import(GuiImportSource::Har, cx))))
                                                .item(
                                                    PopupMenuItem::new(tr("cURL file or folder"))
                                                        .icon(IconName::SquareTerminal)
                                                        .on_click(move |_, _, cx| {
                                                            curl_view.update(cx, |this, cx| {
                                                                this.prompt_for_import(
                                                                    GuiImportSource::Curl,
                                                                    cx,
                                                                );
                                                            });
                                                        }),
                                                )
                                            })),
                                    )
                                    .child(
                                        Button::new("collections-empty-add")
                                            .label(tr("Add new"))
                                            .with_variant(ButtonVariant::Secondary)
                                            .on_click(move |_, _, cx| {
                                                create_view.update(cx, |this, cx| {
                                                    this.queue_gui_intent(
                                                        GuiIntent::CreateCollection {
                                                            parent_id: None,
                                                        },
                                                        cx,
                                                    );
                                                });
                                            }),
                                    )),
        )
    }

    pub(super) fn render_environments_empty_state(&self, cx: &Context<Self>) -> impl IntoElement {
        centered_content(
            "render_environments_empty_state",
            self.render_empty_state_content(cx, "Environments are empty", "Create an environment or import one from Postman")
                .child(v_flex()
                                .w_full()
                                .gap_2()
                                .child(
                                    Button::new("environments-empty-create")
                                        .label(tr("Create environment"))
                                        .icon(Icon::new(IconName::Plus).size(px(14.)))
                                        .with_variant(ButtonVariant::Primary)
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.start_create_environment(window, cx);
                                        })),
                                )
                                .child(
                                    Button::new("environments-empty-import")
                                        .label(tr("Import"))
                                        .icon(Icon::new(IconName::File).size(px(14.)))
                                        .with_variant(ButtonVariant::Secondary)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.prompt_for_import(
                                                GuiImportSource::PostmanEnvironment,
                                                cx,
                                            );
                                        })),
                                )),
        )
    }

    pub(super) fn render_app_header(&self, _cx: &Context<Self>) -> impl IntoElement {
        TitleBar::new().child(
            h_flex()
                .items_center()
                .gap_2()
                .child(Icon::new(IconName::Globe).size(px(16.)))
                .child(div().text_sm().font_weight(gpui_kit::FontWeight::BOLD).child("Rustman"))
                .child(Button::new("quick-open").ghost().xsmall().icon(IconName::Search)
                    .accessibility_label(tr("Quick Open")).tooltip(tr("Quick Open (Cmd/Ctrl+P)"))
                    .on_click(_cx.listener(|this, _, window, cx| this.open_quick_open(window, cx))))
                .when(self.software_update.has_offer() && self.active_module != AppModule::Settings, |row| row
                    .child(Button::new("open-software-update").ghost().xsmall()
                        .label(tr("Update available"))
                        .on_click(_cx.listener(|this, _, _, cx| this.set_module(AppModule::Settings, cx)))))
                .children({
                    #[cfg(feature = "acceptance")]
                    { Some(self.acceptance_controls(_cx)) }
                    #[cfg(not(feature = "acceptance"))]
                    { None::<AnyElement> }
                }),
        )
    }

    pub(super) fn render_method_pill(&self, cx: &Context<Self>, method: &str, color: Hsla) -> impl IntoElement {
        Tag::custom(color, cx.theme().background, color)
            .xsmall()
            .rounded(cx.theme().radius / 2.)
            .child(method.to_string())
    }
}
