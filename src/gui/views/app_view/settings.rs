use super::*;
use crate::gui::session::Language;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::component::description_list::DescriptionList;
use gpui_kit::component::select::Select;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{label::Label, text::TextView};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SettingsToggleAction {
    ExpandNavigation,
    SidebarOnLeft,
}

fn updated_navigation_settings(
    action: SettingsToggleAction,
    checked: bool,
    expand_navigation: bool,
    sidebar_on_left: bool,
) -> (bool, bool) {
    match action {
        SettingsToggleAction::ExpandNavigation => (checked, sidebar_on_left),
        SettingsToggleAction::SidebarOnLeft => (expand_navigation, checked),
    }
}

impl RustmanAppView {
    pub(super) fn render_settings_module(&self, cx: &Context<Self>) -> impl IntoElement {
        v_flex()
            .flex_1()
            .h_full()
            .min_h_0()
            .bg(cx.theme().background)
            .child(self.render_app_header(cx))
            .child(
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .child(
                        v_flex()
                            .flex_1()
                            .min_h_0()
                            .p(PANEL_PADDING)
                            .gap_0()
                            .overflow_y_scrollbar()
                            .child(self.render_settings_section(
                                cx,
                                IconName::Settings,
                                "General",
                                "Configure navigation and inspect application defaults.",
                                self.render_settings_general(cx).into_any_element(),
                            ))
                            .child(self.render_settings_section(
                                cx,
                                IconName::Folder,
                                "Native Storage",
                                "Rustman's native persistence stack.",
                                self.render_settings_storage(cx).into_any_element(),
                            ))
                            .child(self.render_settings_section(
                                cx,
                                IconName::Star,
                                "Theme",
                                "Control background and accent color.",
                                self.render_settings_theme(cx).into_any_element(),
                            ))
                            .child(self.render_settings_section(
                                cx,
                                IconName::Settings,
                                "Runtime",
                                "Native protocol and execution capabilities.",
                                self.render_settings_runtime(cx).into_any_element(),
                            ))
                            .child(self.render_settings_section(cx, IconName::Globe, "HTTP Proxies",
                                "Opt-in routing for REST, GraphQL HTTP and SSE. WebSocket subscriptions use direct connections.",
                                Button::new("workspace-network-settings").label(tr("Configure proxies")).icon(IconName::Settings)
                                    .on_click(cx.listener(|this, _, window, cx| this.edit_workspace_network(window, cx))).into_any_element()))
                            .child(self.render_settings_section(cx, IconName::CircleCheck, "TLS Certificates",
                                tls_settings::TLS_SETTINGS_DESCRIPTION,
                                self.render_tls_profiles(cx).into_any_element())),
                    ),
            )
    }

    pub(super) fn open_native_migration_preview(&mut self, content: String, cx: &mut Context<Self>) {
        self.open_deferred_dialog(cx, move |dialog, window, _cx| {
                let layout = ui_layout::DialogLayout::new(window.viewport_size(), px(760.));
                layout.frame(dialog)
                    .title(tr("Native migration preview (read-only)"))
                    .child(
                        layout.pane(px(420.)).child(
                            TextView::markdown(
                                "native-migration-report",
                                content.replace('\n', "  \n"))
                            .scrollable(true)
                            .selectable(true),
                        ),
                    )
        });
    }

    pub(super) fn render_settings_section(
        &self,
        cx: &Context<Self>,
        icon: IconName,
        title: &str,
        subtitle: &str,
        content: AnyElement,
    ) -> impl IntoElement {
        h_flex()
            .items_start()
            .flex_wrap()
            .w_full()
            .min_w_0()
            .border_b_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().background)
            .child(
                v_flex()
                    .w(px(212.))
                    .flex_none()
                    .p(px(12.))
                    .gap_2()
                    .child(
                        h_flex()
                            .items_center()
                            .gap_2()
                            .child(
                                h_flex()
                                    .size(px(32.))
                                    .flex_none()
                                    .rounded(cx.theme().radius)
                                    .bg(cx.theme().secondary)
                                    .items_center()
                                    .justify_center()
                                    .child(Icon::new(icon).size(px(24.)).text_color(cx.theme().muted_foreground)),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(gpui_kit::FontWeight::BOLD)
                                    .child(tr(title).to_string()),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(tr(subtitle).to_string()),
                    ),
            )
            .child(v_flex().flex_1().flex_basis(px(420.)).min_w_0().p(px(12.)).gap(px(12.)).child(content))
    }

    fn render_language_picker(&self, cx: &Context<Self>) -> impl IntoElement {
        let choices = [
            (Language::System, tr("Follow system")),
            (Language::English, "English"),
            (Language::SimplifiedChinese, "简体中文"),
            (Language::German, "Deutsch"),
        ];
        v_flex()
            .gap_2()
            .child(self.render_settings_field_label(cx, Some(IconName::Globe), "Language", ""))
            .child(h_flex().gap_1().flex_wrap().children(choices.into_iter().enumerate().map(
                |(index, (language, name))| {
                    Button::new(("settings-language", index))
                        .label(name)
                        .selected(self.settings.language == language)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.settings.language = language;
                            crate::gui::i18n::apply(language, cx);
                            let body_type = this.rest.body_type_select.read(cx).selected_value().copied();
                            this.rest.body_input.update(cx, |state, cx| {
                                state.set_placeholder(
                                    rest::request::rest_body_editor_placeholder(body_type),
                                    window,
                                    cx,
                                );
                            });
                            this.schedule_gui_session_save(cx);
                            cx.notify();
                            cx.refresh_windows();
                        }))
                },
            )))
            .child(Label::new(tr("The language is saved in this workspace."))
                .text_xs().text_color(cx.theme().muted_foreground))
    }

    pub(super) fn render_settings_general(&self, cx: &Context<Self>) -> impl IntoElement {
        v_flex()
            .gap(px(12.))
            .child(self.render_language_picker(cx))
            .child(self.render_software_update(cx))
            .child(Button::new("keyboard-shortcuts")
                .label(tr("Keyboard shortcuts"))
                .tooltip_with_action(tr("Show keyboard shortcuts"), &crate::gui::actions::ShowShortcuts, None)
                .on_click(cx.listener(|this, _, _, cx| this.open_shortcuts_help(cx))))
            .child(self.render_capability_row(
                cx,
                IconName::CaseSensitive,
                "Query parameters encoding",
                "RFC 3986",
                "Special characters are encoded automatically when requests are sent.",
            ))
            .child(self.render_capability_row(
                cx,
                IconName::Settings,
                "Telemetry",
                "Off",
                "Rustman does not collect usage telemetry.",
            ))
            .child(
                self.render_fill_box(
                    cx,
                    "Navigation",
                    v_flex()
                        .gap_3()
                        .child(self.render_toggle_row(
                            cx,
                            "Expand navigation",
                            self.settings.expand_navigation,
                            SettingsToggleAction::ExpandNavigation,
                        ))
                        .child(self.render_toggle_row(
                            cx,
                            "Sidebar on left",
                            self.settings.sidebar_on_left,
                            SettingsToggleAction::SidebarOnLeft,
                        )),
                ),
            )
    }

    pub(super) fn render_settings_storage(&self, cx: &Context<Self>) -> impl IntoElement {
        v_flex()
            .gap(px(12.))
            .child(self.render_capability_row(
                cx,
                IconName::Folder,
                "Database",
                "Turso",
                "Collections, environments, history, and GUI sessions use native Rustman storage.",
            ))
            .child(self.render_capability_row(
                cx,
                IconName::Settings,
                "Workspace mode",
                "Local",
                "Workspace data remains on this device unless it is explicitly exported.",
            ))
            .child(self.render_workspace_actions(cx))
            .child(self.render_workspace_backup_actions(cx))
            .child(Button::new("credential-persistence-policy")
                .label(tr("Credentials and private content"))
                .icon(IconName::Info)
                .tooltip(tr("Review plaintext storage, session-only values and export limits"))
                .on_click(cx.listener(|this, _, _, cx| this.open_credential_policy(cx))))
            .when(self.native_migration_preview_available, |this| {
                this.child(
                    Button::new("native-migration-preview")
                        .label(tr("Inspect migration issue"))
                        .icon(IconName::Search)
                        .tooltip(tr("Read-only: inspect the blocked legacy migration"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.queue_gui_intent(GuiIntent::PreviewNativeMigration, cx);
                        })),
                )
            })
    }

    pub(super) fn render_settings_theme(&self, cx: &Context<Self>) -> impl IntoElement {
        v_flex()
            .gap(px(12.))
            .child(self.render_settings_select(
                cx,
                IconName::Star,
                "Background",
                &self.settings.theme_background_select,
                "System follows the OS; Light and Dark remain fixed.",
            ))
            .child(self.render_settings_select(
                cx,
                IconName::Star,
                "Accent color",
                &self.settings.accent_select,
                "",
            ))
    }

    pub(super) fn render_settings_runtime(&self, cx: &Context<Self>) -> impl IntoElement {
        v_flex()
            .gap(px(12.))
            .child(Button::new("preview-diagnostics").label(tr("Preview diagnostic export"))
                .on_click(cx.listener(|this, _, _, cx| { this.queue_gui_intent(GuiIntent::PreviewDiagnostics, cx); })))
            .child(self.render_capability_row(
                cx,
                IconName::Settings,
                "Network runtime",
                "Native Rust",
                "HTTP, GraphQL, gRPC, WebSocket, SSE, Socket.IO, MQTT, CoAP, TCP, UDP and serial use Rust adapters. Capabilities are protocol-specific.",
            ))
            .child(self.render_capability_row(
                cx,
                IconName::Settings,
                "TLS provider",
                "rustls",
                "Secure network adapters validate peer certificates. Trust configuration and explicitly supported exceptions are protocol-specific.",
            ))
            .child(self.render_capability_row(
                cx,
                IconName::CaseSensitive,
                "Request scripts",
                "Isolated Boa worker",
                "Pre-request and post-request JavaScript run outside the GUI event loop.",
            ))
            .child(self.render_capability_row(
                cx,
                IconName::Folder,
                "Services",
                "Available",
                "Network and industrial services serve external peers independently of client configuration. Saved definitions do not restart listeners automatically.",
            ))
    }

    pub(super) fn render_settings_select(
        &self,
        cx: &Context<Self>,
        icon: IconName,
        title: &str,
        select_state: &Entity<SelectState<SearchableVec<LocalizedOption>>>,
        description: &str,
    ) -> impl IntoElement {
        v_flex().id(("settings-select", select_state.entity_id()))
            .w_full().min_w_0().gap(LABEL_GAP)
            .child(DescriptionList::new()
            .columns(1)
            .label_width(px(232.))
            .bordered(false)
            .item(
                self.render_settings_field_label(cx, Some(icon), title, ""),
                Select::new(select_state).into_any_element(),
                1,
            ))
            .child(Label::new(tr(description).to_string()).text_xs()
                .text_color(cx.theme().muted_foreground).whitespace_normal())
    }

    fn render_capability_row(
        &self,
        cx: &Context<Self>,
        icon: IconName,
        title: &str,
        value: &str,
        description: &str,
    ) -> impl IntoElement {
        // Scope the value and description labels to their row for accessibility.
        v_flex().id(format!("settings-capability-{title}"))
            .w_full().min_w_0().gap(LABEL_GAP)
            .child(DescriptionList::new()
            .columns(1)
            .label_width(px(232.))
            .bordered(false)
            .item(
                self.render_settings_field_label(cx, Some(icon), title, ""),
                Label::new(tr(value).to_string())
                    .text_sm()
                    .font_weight(gpui_kit::FontWeight::MEDIUM)
                    .into_any_element(),
                1,
            ))
            .child(Label::new(tr(description).to_string()).text_xs()
                .text_color(cx.theme().muted_foreground).whitespace_normal())
    }

    fn render_toggle_row(
        &self,
        cx: &Context<Self>,
        label: &str,
        on: bool,
        action: SettingsToggleAction,
    ) -> impl IntoElement {
        let view = cx.entity().clone();
        let switch = Switch::new(gpui_kit::ElementId::Name(format!("toggle-{}", label).into()))
            .checked(on)
            .tooltip(tr("This setting is saved locally"))
            .on_click(move |checked, _, cx| {
                view.update(cx, |this, cx| {
                    let (expand_navigation, sidebar_on_left) = updated_navigation_settings(
                        action,
                        *checked,
                        this.settings.expand_navigation,
                        this.settings.sidebar_on_left,
                    );
                    this.settings.expand_navigation = expand_navigation;
                    this.settings.sidebar_on_left = sidebar_on_left;
                    this.schedule_gui_session_save(cx);
                    cx.notify();
                });
            });
        DescriptionList::new()
            .columns(1)
            .label_width(px(232.))
            .bordered(false)
            .item(
                self.render_settings_field_label(cx, None, label, ""),
                switch.into_any_element(),
                1,
            )
    }

    fn render_settings_field_label(
        &self,
        cx: &Context<Self>,
        icon: Option<IconName>,
        title: &str,
        description: &str,
    ) -> AnyElement {
        v_flex()
            .w_full().min_w_0()
            .gap_1()
            .child(
                h_flex()
                    .w_full().min_w_0()
                    .items_center()
                    .gap_2()
                    .when_some(icon, |this, icon| {
                        this.child(
                            Icon::new(icon)
                                .size(px(12.)).flex_shrink_0()
                                .text_color(cx.theme().muted_foreground),
                        )
                    })
                    .child(
                        div()
                            .flex_1().min_w_0().whitespace_normal()
                            .text_sm()
                            .font_weight(gpui_kit::FontWeight::BOLD)
                            .child(tr(title).to_string()),
                    ),
            )
            .when(!description.is_empty(), |this| {
                this.child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(tr(description).to_string()),
                )
            })
            .into_any_element()
    }
}
