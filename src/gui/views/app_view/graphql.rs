use gpui_kit::component::input::{Editor, EditorState};
pub(super) mod workspace;

use super::*;
use gpui_kit::component::label::Label;
use super::response_inspection::ResponseTarget;
use super::response_presentation::{response_text_view_id, ResponseBodyKind};
use apollo_parser::{cst, Parser};
use crate::gui::snapshot::KeyValueItem;
use crate::gui::views::app_view::common::{format_tab_label, has_non_empty_text};
use base64::Engine as _;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::description_list::DescriptionList;
use gpui_kit::component::input::Input;
use gpui_kit::component::menu::{DropdownMenu, PopupMenuItem};
use gpui_kit::component::select::Select;
use gpui_kit::component::table::DataTable;
use gpui_kit::component::text::TextView;
use gpui_kit::component::Disableable;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum GraphqlAuthKind {
    None,
    Basic,
    Bearer,
    ApiKey,
}

#[derive(Clone, Copy)]
pub(super) enum GraphqlEditorKind {
    Query,
    Variables,
}

fn graphql_connect_button_label(state: ConnectionState) -> &'static str {
    protocol_connection_button_label(state, "Connect", "Disconnect", "Disconnecting")
}

fn graphql_editor_primary_action_label(
    pending: bool,
    operation_kind: Option<GraphqlOperationKind>,
) -> &'static str {
    match (pending, operation_kind) {
        (true, Some(GraphqlOperationKind::Subscription)) => tr("Stop"),
        (true, _) => tr("Cancel"),
        (false, _) => tr("Run"),
    }
}

fn graphql_editor_primary_action_key(
    pending: bool,
    operation_kind: Option<GraphqlOperationKind>,
) -> usize {
    match (pending, operation_kind) {
        (true, Some(GraphqlOperationKind::Subscription)) => 2,
        (true, _) => 1,
        (false, _) => 0,
    }
}

fn graphql_editor_copy_value<'a>(
    editor_kind: GraphqlEditorKind,
    query: &'a str,
    variables: &'a str,
) -> &'a str {
    match editor_kind {
        GraphqlEditorKind::Query => query,
        GraphqlEditorKind::Variables => variables,
    }
}

fn graphql_has_response(response: &ViewResponse) -> bool {
    response.status_code > 0
        || !response.status_text.is_empty()
        || !response.raw_lines.is_empty()
        || !response.headers.is_empty()
}

fn graphql_response_text(response: &ViewResponse, formatted: bool) -> String {
    if formatted && !response.json_lines.is_empty() {
        response.json_lines.join("\n")
    } else {
        response.raw_lines.join("\n")
    }
}

fn graphql_response_headers_text(response: &ViewResponse) -> String {
    response
        .headers
        .iter()
        .map(|(name, value)| format!("{name}: {value}"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn graphql_uses_subscription_log(event_count: usize) -> bool {
    event_count > 1
}

pub(super) fn parse_graphql_operations(source: &str) -> Result<Vec<GraphqlOperation>, String> {
    if source.trim().is_empty() {
        return Ok(Vec::new());
    }

    let syntax_tree = Parser::new(source).parse();
    let message = syntax_tree
        .errors()
        .take(3)
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("; ");
    if !message.is_empty() {
        return Err(format!("GraphQL syntax error: {message}"));
    }

    Ok(syntax_tree
        .document()
        .definitions()
        .filter_map(|definition| match definition {
            cst::Definition::OperationDefinition(operation) => {
                let kind = operation
                    .operation_type()
                    .map(|operation_type| {
                        if operation_type.mutation_token().is_some() {
                            GraphqlOperationKind::Mutation
                        } else if operation_type.subscription_token().is_some() {
                            GraphqlOperationKind::Subscription
                        } else {
                            GraphqlOperationKind::Query
                        }
                    })
                    .unwrap_or(GraphqlOperationKind::Query);
                Some(GraphqlOperation {
                    kind,
                    name: operation.name().map(|name| name.text().to_string()),
                })
            }
            _ => None,
        })
        .collect())
}

pub(super) fn graphql_operation_selection_index(
    operations: &[GraphqlOperation],
    preferred_name: &str,
) -> Option<IndexPath> {
    let selected = operations
        .iter()
        .position(|operation| operation.name.as_deref() == Some(preferred_name))
        .or_else(|| (!operations.is_empty()).then_some(0));
    selected.map(|index| IndexPath::default().row(index))
}

pub(super) fn graphql_auth_kind_from_select_value(value: Option<&str>) -> GraphqlAuthKind {
    match value {
        Some("Basic") => GraphqlAuthKind::Basic,
        Some("Bearer Token") => GraphqlAuthKind::Bearer,
        Some("API Key") => GraphqlAuthKind::ApiKey,
        _ => GraphqlAuthKind::None,
    }
}

pub(super) fn graphql_computed_headers(
    auth_kind: GraphqlAuthKind,
    auth_value: &str,
    auth_username: &str,
    auth_password: &str,
) -> Vec<(String, String)> {
    match auth_kind {
        GraphqlAuthKind::Basic => {
            let username = auth_username.trim();
            let password = auth_password.trim();
            if username.is_empty() && password.is_empty() {
                Vec::new()
            } else {
                let encoded =
                    base64::prelude::BASE64_STANDARD.encode(format!("{username}:{password}"));
                vec![("authorization".to_string(), format!("Basic {encoded}"))]
            }
        }
        GraphqlAuthKind::Bearer => {
            let trimmed = auth_value.trim();
            if trimmed.is_empty() {
                return Vec::new();
            }
            vec![("authorization".to_string(), format!("Bearer {trimmed}"))]
        }
        GraphqlAuthKind::ApiKey => {
            let trimmed = auth_value.trim();
            if trimmed.is_empty() {
                return Vec::new();
            }
            vec![("x-api-key".to_string(), trimmed.to_string())]
        }
        GraphqlAuthKind::None => Vec::new(),
    }
}

pub(super) fn graphql_has_active_manual_authorization_header(headers: &[KeyValueItem]) -> bool {
    headers
        .iter()
        .any(|header| header.enabled && header.key.trim().eq_ignore_ascii_case("authorization"))
}

pub(super) fn graphql_has_computed_headers(
    auth_kind: GraphqlAuthKind,
    auth_value: &str,
    auth_username: &str,
    auth_password: &str,
) -> bool {
    !graphql_computed_headers(auth_kind, auth_value, auth_username, auth_password).is_empty()
}

pub(super) fn graphql_active_header_count(headers: &[KeyValueItem]) -> usize {
    headers
        .iter()
        .filter(|header| {
            header.enabled && (!header.key.trim().is_empty() || !header.value.trim().is_empty())
        })
        .count()
}

pub(super) fn graphql_headers_show_empty_state(
    active_manual_header_count: usize,
    has_computed_headers: bool,
    editor_row_count: usize,
) -> bool {
    active_manual_header_count == 0 && !has_computed_headers && editor_row_count == 0
}

pub(super) fn graphql_effective_auth_kind(
    auth_enabled: bool,
    auth_kind: GraphqlAuthKind,
) -> GraphqlAuthKind {
    if auth_enabled {
        auth_kind
    } else {
        GraphqlAuthKind::None
    }
}

pub(super) fn graphql_auth_empty_state_copy(
    auth_enabled: bool,
    auth_kind: GraphqlAuthKind,
) -> (&'static str, &'static str) {
    if !auth_enabled {
        (
            "Authorization disabled",
            "Enable authorization to send the selected auth configuration with this request.",
        )
    } else if auth_kind == GraphqlAuthKind::None {
        (
            "No authorization configured",
            "Choose Basic, Bearer Token or API Key to configure authentication.",
        )
    } else {
        (
            "Authorization ready",
            "The selected authorization method will be applied to this request.",
        )
    }
}

pub(super) fn graphql_computed_headers_hint(
    auth_enabled: bool,
    auth_kind: GraphqlAuthKind,
) -> &'static str {
    if !auth_enabled {
        "Authorization is disabled, so no computed headers are generated."
    } else if auth_kind == GraphqlAuthKind::None {
        "Authorization-generated headers appear here when Bearer Token or API Key is enabled."
    } else {
        "Authorization-generated headers are read-only in this view."
    }
}

pub(super) fn graphql_headers_action_label(
    auth_enabled: bool,
    auth_kind: GraphqlAuthKind,
) -> &'static str {
    if !auth_enabled {
        "Enable authorization"
    } else if auth_kind == GraphqlAuthKind::None {
        "Configure authorization"
    } else {
        "Open authorization"
    }
}

pub(super) fn graphql_docs_url() -> &'static str {
    "https://docs.hoppscotch.io/documentation/features/graphql-api-testing"
}

pub(super) fn graphql_headers_bulk_text(headers: &[KeyValueItem]) -> String {
    headers
        .iter()
        .filter(|header| header.enabled)
        .map(|header| {
            if header.value.trim().is_empty() {
                header.key.trim().to_string()
            } else {
                format!("{}: {}", header.key.trim(), header.value.trim())
            }
        })
        .filter(|line| !line.trim().is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

pub(super) fn graphql_headers_from_bulk_text(text: &str) -> Vec<KeyValueItem> {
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

pub(super) fn graphql_auth_status_label(
    auth_enabled: bool,
    auth_kind: GraphqlAuthKind,
) -> &'static str {
    if !auth_enabled {
        "Disabled"
    } else if auth_kind == GraphqlAuthKind::None {
        "None"
    } else {
        "Active"
    }
}

impl RustmanAppView {
    pub(super) fn render_graphql_module(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let request_tab_content = match self.graphql.tab {
            GraphqlTab::Query => self
                .render_graphql_query_tab(window, cx)
                .into_any_element(),
            GraphqlTab::Variables => self
                .render_graphql_variables_tab(window, cx)
                .into_any_element(),
            GraphqlTab::Headers => self
                .render_graphql_headers_tab(cx)
                .into_any_element(),
            GraphqlTab::Authorization => self
                .render_graphql_authorization_tab(cx)
                .into_any_element(),
        };
        let response_area = self.render_graphql_response_area(window, cx);
        let connection_state = self.graphql.connection_state;
        let connect_label = graphql_connect_button_label(connection_state);
        let query_label = format_tab_label(
            "Query",
            0,
            has_non_empty_text(&self.graphql.query_input.read(cx).value()),
        );
        let variables_label = format_tab_label(
            "Variables",
            0,
            has_non_empty_text(&self.graphql.variables_input.read(cx).value()),
        );
        let auth_kind = graphql_auth_kind_from_select_value(
            self.graphql
                .auth_type_select
                .read(cx)
                .selected_value()
                .copied(),
        );
        let effective_auth_kind = graphql_effective_auth_kind(self.graphql.auth_enabled, auth_kind);
        let auth_label = format_tab_label(
            "Authorization",
            0,
            effective_auth_kind != GraphqlAuthKind::None,
        );
        let headers_label = format_tab_label(
            "Headers",
            graphql_active_header_count(&self.graphql.request_headers),
            false,
        );
        let graphql_tabs_view = cx.entity().clone();
        let graphql_close_view = cx.entity().clone();
        let graphql_tab_actions_view = cx.entity().clone();

        v_flex()
            .flex_1()
            .h_full()
            .bg(cx.theme().background)
            .child(self.render_app_header(cx))
            .child(
                self.render_module_body(
                    cx,
                    v_flex()
                        .flex_1()
                        .min_h_0()
                        .child(
                            self.render_toolbar_card(
                                cx,
                                h_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .w_full()
                                    .flex_wrap()
                                    .gap_2()
                                    .child(
                                        h_flex()
                                            .flex_1()
                                            .flex_basis(px(240.))
                                            .min_w(px(240.))
                                            .child(
                                                div().flex_1().min_w_0().child(
                                                    Input::new(&self.graphql.url_input)
                                                        .cleanable(true)
                                                        .w_full()
                                                        .disabled(
                                                            connection_state
                                                                != ConnectionState::Disconnected,
                                                        ),
                                                ),
                                            ),
                                    )

                                    .child(Button::new("graphql-url-variables").ghost().label("{ }")
                                        .accessibility_label(tr("Endpoint variables"))
                                        .tooltip(tr("Insert a variable or inspect unresolved endpoint references"))
                                        .disabled(connection_state != ConnectionState::Disconnected)
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.open_endpoint_variables(super::variable_authoring::Endpoint::Graphql, window, cx);
                                        })))
                                    .child(Button::new("graphql-security").ghost().label(tr("Security"))
                                        .accessibility_label(tr("Session authentication and resource TLS / proxy")).tooltip(tr("Session authentication and resource TLS / proxy"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.queue_active_graphql_update(cx);
                                            this.open_network_security(this.current_graphql_draft(cx).request_id, window, cx);
                                        })))
                                    .child(Button::new("graphql-options").ghost().icon(IconName::Settings)
                                        .accessibility_label(tr("Execution options")).tooltip(tr("Execution options")).disabled(connection_state != ConnectionState::Disconnected)
                                        .on_click(cx.listener(|this, _, window, cx| this.edit_graphql_timeout(window, cx))))
                                    .child(
                                        ui_layout::stateful_action((
                                            "graphql-connect",
                                            protocol_connection_button_state_key(connection_state),
                                        ), ["Connect", "Disconnect", "Disconnecting", "Cancel"], window, cx)
                                            .disabled(
                                                connection_state == ConnectionState::Disconnecting,
                                            )
                                            .with_variant(
                                                if connection_state == ConnectionState::Disconnected
                                                {
                                                    ButtonVariant::Primary
                                                } else {
                                                    ButtonVariant::Secondary
                                                },
                                            )
                                            .label(connect_label)
                                            .tooltip(match connection_state {
                                                ConnectionState::Disconnected => {
                                                    "Connect to the GraphQL endpoint"
                                                }
                                                ConnectionState::Disconnecting => {
                                                    "Waiting for the GraphQL connection to close"
                                                }
                                                _ => "Disconnect from the GraphQL endpoint",
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.toggle_graphql_connected(cx);
                                            })),
                                    ),
                            ),
                        )
                        .child(
                            self.render_card(
                                cx,
                                v_flex()
                                    .flex_1()
                                    .min_h_0()
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_h_0()
                                            .child(
                                                div()
                                                    .border_b_1()
                                                    .border_color(cx.theme().border)
                                                    .bg(cx.theme().tab_bar)
                                                    .child(
                                                        h_flex()
                                                            .items_center()
                                                            .child(
                                                                div().flex_1().min_w_0().child(
                                                                    self.workspace_tabs("graphql-request-tabs", self.graphql.active_draft_index)
                                                                    .bg(cx.theme().tab_bar)
                                                                    .menu(true)
                                                                    .on_click(cx.listener(
                                                                        |this, index: &usize, window, cx| {
                                                                            this.select_graphql_draft(
                                                                                *index, window, cx,
                                                                            );
                                                                        },
                                                                    ))
                                                                    .children(
                                                                        self.graphql
                                                                            .drafts
                                                                            .iter()
                                                                            .enumerate()
                                                                            .map(|(index, draft)| {
                                                                                let notes_id = draft.request_id.clone();
                                                                                let close_view = graphql_close_view.clone();
                                                                                let actions_view = graphql_tab_actions_view.clone();
                                                                                let has_other_tabs = self.graphql.drafts.len() > 1;
                                                                                let can_close = has_other_tabs || draft.request_id.is_some();
                                                                                let can_delete = draft.request_id.is_some() || can_close;
                                                                                let delete_disabled = !can_delete
                                                                                    || (index == self.graphql.active_draft_index
                                                                                        && self.graphql.connection_state != ConnectionState::Disconnected);
                                                                                Tab::new()
                                                                                    .label(if draft.request_id.is_none() && draft.title == "Untitled GraphQL Request" {
                                                                                        tr("Untitled GraphQL Request").to_owned()
                                                                                    } else { draft.title.clone() })
                                                                                    .suffix(
                                                                                        h_flex()
                                                                                            .gap_1()
                                                                                            .child(
                                                                                                Button::new(("graphql-tab-actions", index))
                                                                                                    .ghost()
                                                                                                    .xsmall()
                                                                                                    .icon(Icon::new(IconName::Ellipsis).size(px(11.)))
                                                                                                    .dropdown_menu_with_anchor(Anchor::TopRight, workspace_menu(self.focus_handle.clone(), move |mut menu, _, _| {
                                                                                                        let notes_view = actions_view.clone();
                                                                                                        let notes_id = notes_id.clone();
                                                                                                        menu = menu.item(PopupMenuItem::new(tr("Notes...")).icon(IconName::BookOpen).disabled(notes_id.is_none())
                                                                                                            .on_click(move |_, window, cx| {
                                                                                                                if let Some(id) = &notes_id {
                                                                                                                    notes_view.update(cx, |this, cx| this.open_request_notes(id, window, cx));
                                                                                                                }
                                                                                                            }));
                                                                                                        let rename_view = actions_view.clone();
                                                                                                        menu = menu.item(
                                                                                                            PopupMenuItem::new(tr("Rename"))
                                                                                                                .icon(IconName::Replace)
                                                                                                                .on_click(move |_, window, cx| {
                                                                                                                    rename_view.update(cx, |this, cx| {
                                                                                                                        this.begin_rename_graphql_draft(index, window, cx);
                                                                                                                    });
                                                                                                                }),
                                                                                                        );
                                                                                                        let duplicate_view = actions_view.clone();
                                                                                                        menu = menu.item(
                                                                                                            PopupMenuItem::new(tr("Duplicate"))
                                                                                                                .icon(IconName::Copy)
                                                                                                                .on_click(move |_, window, cx| {
                                                                                                                    duplicate_view.update(cx, |this, cx| {
                                                                                                                        this.duplicate_graphql_draft(index, window, cx);
                                                                                                                    });
                                                                                                                }),
                                                                                                        );
                                                                                                        if has_other_tabs {
                                                                                                            let close_others_view = actions_view.clone();
                                                                                                            menu = menu.item(
                                                                                                                PopupMenuItem::new(tr("Close other tabs"))
                                                                                                                    .icon(IconName::WindowClose)
                                                                                                                    .on_click(move |_, window, cx| {
                                                                                                                        close_others_view.update(cx, |this, cx| {
                                                                                                                            this.close_other_graphql_drafts(index, window, cx);
                                                                                                                        });
                                                                                                                    }),
                                                                                                            );
                                                                                                        }
                                                                                                        let delete_view = actions_view.clone();
                                                                                                        menu = menu.separator().item(
                                                                                                            PopupMenuItem::new(tr("Delete"))
                                                                                                                .icon(IconName::Delete)
                                                                                                                .disabled(delete_disabled)
                                                                                                                .on_click(move |_, window, cx| {
                                                                                                                    delete_view.update(cx, |this, cx| {
                                                                                                                        this.delete_graphql_draft(index, window, cx);
                                                                                                                    });
                                                                                                                }),
                                                                                                        );
                                                                                                        menu
                                                                                                    })),
                                                                                            )
                                                                                            .when(can_close, |actions| {
                                                                                                actions.child(
                                                                                                Button::new(("close-graphql-tab", index))
                                                                                                    .ghost()
                                                                                                    .xsmall()
                                                                                                    .icon(Icon::new(IconName::Close).size(px(11.)))
                                                                                                    .accessibility_label(tr("Close GraphQL request tab")).tooltip(tr("Close GraphQL request tab"))
                                                                                                    .on_click(move |_, window, cx| {
                                                                                                        cx.stop_propagation();
                                                                                                        close_view.update(cx, |this, cx| {
                                                                                                            this.close_graphql_draft(index, window, cx);
                                                                                                        });
                                                                                                    }),
                                                                                                )
                                                                                            }),
                                                                                    )
                                                                            }),
                                                                    ),
                                                                ),
                                                            )
                                                            .child(
                                                                Button::new(
                                                                    "graphql-new-request-tab",
                                                                )
                                                                .xsmall()
                                                                .ghost()
                                                                .icon(
                                                                    Icon::new(IconName::Plus)
                                                                        .size(px(14.)),
                                                                )
                                                                .accessibility_label(tr("Create GraphQL request tab")).tooltip(tr("Create GraphQL request tab"))
                                                                .on_click(move |_, window, cx| {
                                                                    graphql_tabs_view.update(
                                                                        cx,
                                                                        |this, cx| {
                                                                            this.create_graphql_draft(window, cx);
                                                                        },
                                                                    );
                                                                }),
                                                            ),
                                                    ),
                                            )
                                            .when(self.graphql.tab_action.is_some(), |this| {
                                                this.child(self.render_graphql_tab_action_panel(cx))
                                            })
                                            .child(
                                                div()
                                                    .border_b_1()
                                                    .border_color(cx.theme().border)
                                                    .bg(cx.theme().tab_bar)
                                                    .child(
                                                        self.workspace_tabs("graphql-tabs", self.graphql.tab as usize)
                                                            .bg(cx.theme().tab_bar)
                                                            .on_click(cx.listener(
                                                                |this, ix: &usize, _, cx| {
                                                                    this.set_graphql_tab(
                                                                        GraphqlTab::from_index(*ix),
                                                                        cx,
                                                                    );
                                                                },
                                                            ))
                                                            .child(Tab::new().label(query_label))
                                                            .child(
                                                                Tab::new().label(variables_label),
                                                            )
                                                            .child(Tab::new().label(headers_label))
                                                            .child(Tab::new().label(auth_label)),
                                                    ),
                                            )
                                            .child(
                                                v_flex()
                                                    .flex_1()
                                                    .min_h_0()
                                                    .p(PANEL_PADDING)
                                                    .bg(cx.theme().background)
                                                    .child(request_tab_content),
                                            ),
                                    )
                                    .child(response_area),
                            ),
                        ),
                ),
            )
    }

    fn render_graphql_tab_action_panel(&self, cx: &Context<Self>) -> impl IntoElement {
        let current_name = match self.graphql.tab_action.as_ref() {
            Some(GraphqlTabAction::Rename { current_name, .. }) => current_name.as_str(),
            None => "",
        };
        h_flex()
            .items_center()
            .gap_2()
            .px_3()
            .py_2()
            .border_b_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().secondary)
            .child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(format!("Rename {current_name}")),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(Input::new(&self.graphql.tab_action_input).w_full()),
            )
            .child(
                Button::new("graphql-tab-action-cancel").with_size(FORM_CONTROL_SIZE)
                    .ghost()
                    .label(tr("Cancel"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.cancel_graphql_tab_action(cx);
                    })),
            )
            .child(
                Button::new("graphql-tab-action-confirm").with_size(FORM_CONTROL_SIZE)
                    .with_variant(ButtonVariant::Primary)
                    .label(tr("Rename"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.confirm_graphql_tab_action(cx);
                    })),
            )
    }

    fn render_graphql_response_area(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let response = &self.graphql.response;
        let has_response = graphql_has_response(response);
        let headers_label = format_tab_label("Headers", response.headers.len(), false);
        let content = if let Some(notice) = &response.retention_notice {
            self.render_empty_state(cx, "Response not retained", notice)
                .into_any_element()
        } else {
            match self.graphql.response_tab {
                GraphqlResponsePaneTab::Json
                    if graphql_uses_subscription_log(self.graphql.subscription_logs.len()) =>
                {
                    self.render_graphql_subscription_log(window, cx)
                        .into_any_element()
                }
                GraphqlResponsePaneTab::Json | GraphqlResponsePaneTab::Raw if has_response => self
                    .render_graphql_body_preview(window, cx)
                    .into_any_element(),
                GraphqlResponsePaneTab::Json | GraphqlResponsePaneTab::Raw => self
                    .render_empty_state(
                        cx,
                        if self.graphql.is_operation_pending { "Waiting for GraphQL response" } else { "No GraphQL response" },
                        if self.graphql.is_operation_pending { "The operation is active. Use Cancel to stop waiting; cancellation cannot undo remote effects." } else { "Connect to an endpoint and run a query." },
                    )
                    .into_any_element(),
                GraphqlResponsePaneTab::Headers if !response.headers.is_empty() => v_flex()
                    .flex_1()
                    .min_h_0()
                    .child(
                        self.render_section_header(
                            cx,
                            "Response Headers",
                            Button::new("graphql-response-copy-headers")
                                .xsmall()
                                .ghost()
                                .accessibility_label(tr("Copy all retained response headers")).tooltip(tr("Copy all retained response headers"))
                                .icon(Icon::new(IconName::Copy).size(px(14.)))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.copy_rest_response_text(
                                        graphql_response_headers_text(&this.graphql.response),
                                        cx,
                                    );
                                })),
                        ),
                    )
                    .child(self.render_response_filter(ResponseTarget::Graphql, false, cx))
                    .child(
                        div().flex_1().min_h_0().child(
                            DataTable::new(&self.graphql.response_headers_table)
                                .bordered(true)
                                .stripe(false),
                        ),
                    )
                    .into_any_element(),
                GraphqlResponsePaneTab::Headers => self
                    .render_empty_state(
                        cx,
                        "No response headers",
                        "Response headers will appear here.",
                    )
                    .into_any_element(),
            }
        };

        v_flex()
            .flex_1()
            .min_h_0()
            .border_t_1()
            .border_color(cx.theme().border)
            .child(
                ui_layout::status_strip(cx)
                    .child(
                        h_flex().gap_1().child(if self.graphql.is_operation_pending { tr("Retained status:") } else { tr("Status:") }).child(
                            div()
                                .text_color(if has_response {
                                    ui_layout::response_status_color(
                                        response.status_code,
                                        &response.status_text,
                                        cx,
                                    )
                                } else {
                                    cx.theme().muted_foreground
                                })
                                .child(if has_response {
                                    if response.status_code > 0 {
                                        format!(
                                            "{} - {}",
                                            response.status_code, response.status_text
                                        )
                                    } else {
                                        response.status_text.clone()
                                    }
                                } else {
                                    if self.graphql.is_operation_pending { tr("Waiting...") } else { tr("No response yet") }.to_string()
                                }),
                        ),
                    )
                    .child(if has_response {
                        format!("{} {} ms", tr("Time:"), response.time_ms)
                    } else {
                        format!("{} --", tr("Time:"))
                    })
                    .child(if has_response {
                        format!("{} {:.2} KB", tr("Size:"), response.size_kb)
                    } else {
                        format!("{} --", tr("Size:"))
                    })
                    .when(self.graphql.schema.is_some(), |this| {
                        this.child(div().text_color(cx.theme().muted_foreground).child(self.graphql.schema_lifecycle.badge()))
                    })
                    .when(self.graphql.is_operation_pending, |this| {
                        this.child(Label::new(tr("Operation active; retained data is not completion")).text_xs().text_color(cx.theme().muted_foreground))
                    })
                    .child(div().flex_1())
                    .child(self.response_captures_button(ResponseTarget::Graphql, cx)),
            )
            .child(
                self.workspace_tabs("graphql-response-tabs", self.graphql.response_tab as usize)
                    .on_click(cx.listener(|this, index: &usize, _, cx| {
                        this.set_graphql_response_tab(
                            GraphqlResponsePaneTab::from_index(*index),
                            cx,
                        );
                    }))
                    .child(Tab::new().label("JSON"))
                    .child(Tab::new().label(tr("Raw")))
                    .child(Tab::new().label(headers_label)),
            )
            .child(v_flex().flex_1().min_h_0().child(content))
    }

    fn render_graphql_body_preview(
        &self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let formatted = self.graphql.response_tab == GraphqlResponsePaneTab::Json;
        let presentation = &self.graphql.response_presentation;
        let target = ResponseTarget::Graphql;
        let content = if let Some(found) = self.render_response_match(target, cx) {
            found
        } else {
            let markdown = if formatted && presentation.kind != ResponseBodyKind::Html {
                presentation.primary.clone()
            } else {
                presentation.raw.clone()
            };
            div()
                .flex_1()
                .min_h_0()
                .p(PANEL_PADDING)
                .child(
                    TextView::markdown(
                        response_text_view_id(
                            if formatted {
                                "graphql-primary"
                            } else {
                                "graphql-raw"
                            },
                            self.graphql.response_revision,
                        ),
                        markdown)
                    .scrollable(true)
                    .selectable(true),
                )
                .into_any_element()
        };
        v_flex()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .overflow_hidden()
            .child(self.render_graphql_response_actions(formatted, cx))
            .child(self.render_response_search_bar(target, cx))
            .when(
                presentation.limited && !self.response_search_active(target),
                |this| this.child(Self::response_preview_notice(cx)),
            )
            .child(content)
    }

    fn render_graphql_response_actions(
        &self,
        formatted: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let clear_view = cx.entity().clone();
        self.render_section_header(
            cx,
            "Response Body",
            h_flex()
                .gap_1()
                .child(
                    Button::new("graphql-response-download")
                        .xsmall()
                        .ghost()
                        .accessibility_label(tr("Download full retained raw response")).tooltip(tr("Download full retained raw response"))
                        .icon(Icon::new(IconName::ArrowDown).size(px(14.)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.download_graphql_response(&this.graphql.response.clone(), cx);
                        })),
                )
                .child(
                    Button::new("graphql-response-copy")
                        .xsmall()
                        .ghost()
                        .tooltip(if formatted {
                            "Copy full retained JSON response"
                        } else {
                            "Copy full retained raw response"
                        })
                        .icon(Icon::new(IconName::Copy).size(px(14.)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.copy_rest_response_text(
                                graphql_response_text(&this.graphql.response, formatted),
                                cx,
                            );
                        })),
                )
                .child(
                    Button::new("graphql-response-more")
                        .xsmall()
                        .ghost()
                        .accessibility_label(tr("GraphQL response actions")).tooltip(tr("GraphQL response actions"))
                        .icon(Icon::new(IconName::Ellipsis).size(px(14.)))
                        .dropdown_menu_with_anchor(
                            Anchor::TopRight,
                            workspace_menu(self.focus_handle.clone(), move |menu, _, _| {
                                let clear_view = clear_view.clone();
                                menu.item(
                                    PopupMenuItem::new(tr("Clear response"))
                                        .icon(IconName::Delete)
                                        .on_click(move |_, _, cx| {
                                            clear_view.update(cx, |this, cx| {
                                                this.clear_graphql_response(cx);
                                            });
                                        }),
                                )
                            }),
                        ),
                ),
        )
    }

    fn render_graphql_subscription_log(
        &self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        v_flex()
            .flex_1()
            .min_h_0()
            .child(self.render_section_header(
                cx,
                &format!(
                    "Subscription Log ({})",
                    self.graphql.subscription_logs.len()
                ),
                self.render_realtime_log_controls(cx, RealtimeLogKind::Graphql),
            ))
            .child(self.render_virtual_log(
                crate::gui::views::app_view::realtime::logs::TrafficScope::Graphql,
                self.graphql.subscription_logs.iter().enumerate().map(|(index, entry)| (
                    RealtimeLogTarget::Graphql(index), entry.expanded,
                )).collect(),
                &self.graphql.subscription_log_scroll,
                ("No subscription events yet", "Run a subscription to inspect incoming events."),
                cx,
            ))
    }

    pub(super) fn render_graphql_query_tab(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        self.render_graphql_editor(
            window,
            cx,
            GraphqlEditorKind::Query,
            "Query",
            &self.graphql.query_input,
        )
    }

    pub(super) fn render_graphql_variables_tab(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        self.render_graphql_editor(
            window,
            cx,
            GraphqlEditorKind::Variables,
            "Variables",
            &self.graphql.variables_input,
        )
    }

    fn render_graphql_editor(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
        editor_kind: GraphqlEditorKind,
        title: &str,
        input: &gpui_kit::Entity<EditorState>,
    ) -> impl IntoElement {
        let is_connected = self.graphql.connection_state == ConnectionState::Connected;
        let editor_index = match editor_kind {
            GraphqlEditorKind::Query => 0usize,
            GraphqlEditorKind::Variables => 1usize,
        };
        let show_save = matches!(editor_kind, GraphqlEditorKind::Query);
        let copy_value = graphql_editor_copy_value(
            editor_kind,
            &self.graphql.query_input.read(cx).value(),
            &self.graphql.variables_input.read(cx).value(),
        )
        .to_string();
        let editor_is_empty = copy_value.is_empty();
        v_flex()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .gap_2()
            .child(
                self.render_section_header(
                    cx,
                    title,
                    ui_layout::editor_actions()
                        .child(if show_save {
                            div()
                                .w(px(220.))
                                .h(ui_layout::FORM_CONTROL_HEIGHT)
                                .flex_none()
                                .child(
                                    Select::new(&self.graphql.operation_select)
                                        .with_size(FORM_CONTROL_SIZE)
                                        .w_full()
                                        .disabled(self.graphql.operations.is_empty())
                                        .placeholder(if self.graphql.operation_parse_error.is_some() {
                                            tr("Invalid GraphQL document")
                                        } else {
                                            tr("No operation")
                                        }),
                                )
                                .into_any_element()
                        } else {
                            div().into_any_element()
                        })
                        .child(
                            Button::new((
                                "gql-editor-run",
                                editor_index * 10
                                    + graphql_editor_primary_action_key(
                                        self.graphql.is_operation_pending,
                                        self.graphql.active_operation_kind,
                                    ),
                            ))
                                .xsmall()
                                .with_variant(ButtonVariant::Primary)
                                .disabled(!is_connected)
                                .icon(
                                    Icon::new(if self.graphql.is_operation_pending {
                                        IconName::CircleX
                                    } else {
                                        IconName::ArrowRight
                                    })
                                    .size(px(14.)),
                                )
                                .label(graphql_editor_primary_action_label(
                                    self.graphql.is_operation_pending,
                                    self.graphql.active_operation_kind,
                                ))
                                .tooltip(if is_connected {
                                    if self.graphql.is_operation_pending {
                                        "Cancel the active GraphQL operation"
                                    } else {
                                        "Run the selected GraphQL operation"
                                    }
                                } else {
                                    "Connect to the GraphQL endpoint before running"
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.run_graphql_operation(cx);
                                })),
                        )
                        .child(if show_save {
                            Button::new(("gql-editor-save", editor_index))
                                .xsmall()
                                .ghost()
                                .icon(Icon::new(IconName::File).size(px(14.)))
                                .label(tr("Save"))
                                .accessibility_label(tr("Save GraphQL request drafts")).tooltip(tr("Save GraphQL request drafts"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.save_active_graphql_request(cx);
                                }))
                                .into_any_element()
                        } else {
                            div().into_any_element()
                        })
                        .when(show_save, |actions| {
                            actions.child(Button::new(("gql-examples", editor_index)).xsmall().ghost().label(tr("Examples"))
                                .disabled(self.graphql.is_operation_pending)
                                .on_click(cx.listener(|this, _, window, cx| this.open_payload_examples(window, cx))))
                            .child(
                                Button::new(("gql-editor-schema", editor_index))
                                    .xsmall()
                                    .ghost()
                                    .selected(self.graphql.schema_panel_open)
                                    .accessibility_label(tr("Toggle GraphQL schema explorer")).tooltip(tr("Toggle GraphQL schema explorer"))
                                    .icon(Icon::new(IconName::BookOpen).size(px(14.)))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.toggle_graphql_schema_explorer(cx);
                                    })),
                            )
                        })
                        .child(
                            Button::new(("gql-editor-docs", editor_index))
                                .xsmall()
                                .ghost()
                                .icon(Icon::new(IconName::ExternalLink).size(px(14.)))
                                .accessibility_label(tr("Open GraphQL documentation")).tooltip(tr("Open GraphQL documentation"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.open_graphql_docs(cx);
                                })),
                        )
                        .child(
                            Button::new(("gql-editor-clear", editor_index))
                                .xsmall()
                                .ghost()
                                .icon(Icon::new(IconName::Delete).size(px(14.)))
                                .disabled(editor_is_empty)
                                .accessibility_label(format!("Clear {}", title.to_ascii_lowercase()))
                                .tooltip(format!("Clear {}", title.to_ascii_lowercase()))
                                .on_click(cx.listener(move |this, _, window, cx| match editor_kind {
                                    GraphqlEditorKind::Query => this.clear_graphql_query(window, cx),
                                    GraphqlEditorKind::Variables => {
                                        this.clear_graphql_variables(window, cx)
                                    }
                                })),
                        )
                        .child(
                            Button::new(("gql-editor-wrap", editor_index))
                                .xsmall()
                                .ghost()
                                .selected(match editor_kind {
                                    GraphqlEditorKind::Query => self.graphql.query_soft_wrap,
                                    GraphqlEditorKind::Variables => {
                                        self.graphql.variables_soft_wrap
                                    }
                                })
                                .icon(Icon::new(IconName::Maximize).size(px(14.)))
                                .accessibility_label(format!("Toggle {} line wrap", title.to_ascii_lowercase()))
                                .tooltip(format!("Toggle {} line wrap", title.to_ascii_lowercase()))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.toggle_graphql_editor_soft_wrap(editor_kind, window, cx);
                                })),
                        )
                        .child(
                            Button::new(("gql-editor-prettify", editor_index))
                                .xsmall()
                                .ghost()
                                .icon(Icon::new(IconName::Replace).size(px(14.)))
                                .disabled(editor_is_empty)
                                .tooltip(format!("Format {}", title.to_ascii_lowercase()))
                                .on_click(cx.listener(move |this, _, window, cx| match editor_kind {
                                    GraphqlEditorKind::Query => this.prettify_graphql_query(window, cx),
                                    GraphqlEditorKind::Variables => {
                                        this.prettify_graphql_variables(window, cx)
                                    }
                                })),
                        )
                        .child(
                            Button::new(("gql-editor-copy", editor_index))
                                .xsmall()
                                .ghost()
                                .icon(Icon::new(IconName::Copy).size(px(14.)))
                                .disabled(editor_is_empty)
                                .tooltip(format!("Copy {}", title.to_ascii_lowercase()))
                                .on_click(cx.listener(move |this, _, _, cx| match editor_kind {
                                    GraphqlEditorKind::Query => {
                                        this.copy_graphql_query(copy_value.clone(), cx)
                                    }
                                    GraphqlEditorKind::Variables => {
                                        this.copy_graphql_variables(copy_value.clone(), cx)
                                    }
                                })),
                        ),
                ),
            )
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .bg(cx.theme().background)
                    .child(
                        v_flex()
                            .flex_1()
                            .h_full()
                            .min_w_0()
                            .min_h_0()
                            .overflow_hidden()
                            .child(self.render_editor_box(
                                cx,
                                &format!("{} editor", title),
                                Editor::new(input).h_full(),
                            )),
                    )
                    .when(show_save && self.graphql.schema_panel_open, |this| {
                        this.child(self.render_graphql_schema_explorer(window, cx))
                    }),
            )
    }

    pub(super) fn render_graphql_headers_tab(&self, cx: &Context<Self>) -> impl IntoElement {
        let auth_kind = graphql_auth_kind_from_select_value(
            self.graphql
                .auth_type_select
                .read(cx)
                .selected_value()
                .copied(),
        );
        let effective_auth_kind = graphql_effective_auth_kind(self.graphql.auth_enabled, auth_kind);
        let auth_username = self
            .graphql
            .auth_username_input
            .read(cx)
            .value()
            .to_string();
        let auth_password = self
            .graphql
            .auth_password_input
            .read(cx)
            .value()
            .to_string();
        let auth_value = self.graphql.auth_token_input.read(cx).value().to_string();
        let has_computed_headers =
            graphql_has_computed_headers(
                effective_auth_kind,
                &auth_value,
                &auth_username,
                &auth_password,
            ) && !graphql_has_active_manual_authorization_header(&self.graphql.request_headers);
        let has_manual_authorization_override =
            graphql_has_active_manual_authorization_header(&self.graphql.request_headers);
        let active_manual_header_count = graphql_active_header_count(&self.graphql.request_headers);
        let computed_headers_hint = if has_manual_authorization_override {
            "A manual Authorization header is active, so computed auth headers stay hidden."
        } else {
            graphql_computed_headers_hint(self.graphql.auth_enabled, auth_kind)
        };
        let headers_action_label =
            graphql_headers_action_label(self.graphql.auth_enabled, auth_kind);
        let show_empty_state = graphql_headers_show_empty_state(
            active_manual_header_count,
            has_computed_headers,
            self.graphql.headers_editor.rows.len(),
        );

        v_flex()
            .flex_1()
            .min_h_0()
            .gap(WORKSPACE_GAP)
            .child(
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .gap_2()
                    .child(
                        self.render_section_header(
                            cx,
                            "Headers",
                            h_flex()
                                .gap_1()
                                .child(
                                    Button::new("gql-headers-docs")
                                        .xsmall()
                                        .ghost()
                                        .icon(Icon::new(IconName::BookOpen).size(px(14.)))
                                        .accessibility_label(tr("Open GraphQL documentation")).tooltip(tr("Open GraphQL documentation"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.open_graphql_docs(cx);
                                        })),
                                )
                                .child(
                                    Button::new("gql-headers-clear")
                                        .xsmall()
                                        .ghost()
                                        .icon(Icon::new(IconName::Delete).size(px(14.)))
                                        .disabled(self.graphql.headers_editor.rows.is_empty())
                                        .accessibility_label(tr("Clear GraphQL headers")).tooltip(tr("Clear GraphQL headers"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.clear_key_value_editor_rows(KeyValueKind::GraphqlHeaders, cx);
                                        })),
                                )
                                .child(
                                    Button::new("gql-headers-wrap")
                                        .xsmall()
                                        .ghost()
                                        .selected(self.graphql.headers_bulk_soft_wrap)
                                        .disabled(!self.graphql.headers_bulk_mode)
                                        .icon(Icon::new(IconName::Maximize).size(px(14.)))
                                        .accessibility_label(tr("Toggle bulk editor line wrap")).tooltip(tr("Toggle bulk editor line wrap"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.toggle_graphql_headers_bulk_soft_wrap(window, cx);
                                        })),
                                )
                                .child(
                                    Button::new("gql-headers-bulk")
                                        .xsmall()
                                        .ghost()
                                        .selected(self.graphql.headers_bulk_mode)
                                        .icon(Icon::new(IconName::Replace).size(px(14.)))
                                        .accessibility_label(if self.graphql.headers_bulk_mode {
                                            "Edit GraphQL headers as rows"
                                        } else {
                                            "Edit GraphQL headers in bulk"
                                        })
                                        .tooltip(tr("Toggle bulk editing"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.toggle_graphql_headers_bulk_mode(window, cx);
                                        })),
                                )
                                .child(self.request_table_actions(KeyValueKind::GraphqlHeaders, self.graphql.headers_bulk_mode, cx))
                                .child(
                                    Button::new("gql-headers-add")
                                        .xsmall()
                                        .ghost()
                                        .disabled(self.graphql.headers_bulk_mode)
                                        .icon(Icon::new(IconName::Plus).size(px(14.)))
                                        .accessibility_label(tr("Add GraphQL header")).tooltip(tr("Add GraphQL header"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.append_key_value_row(
                                                KeyValueKind::GraphqlHeaders,
                                                window,
                                                cx,
                                            );
                                        })),
                                ),
                        ),
                    )
                    .child(if self.graphql.headers_bulk_mode {
                        v_flex()
                            .flex_1()
                            .min_h_0()
                            .child(self.render_fill_box(
                                cx,
                                "Bulk edit",
                                Editor::new(&self.graphql.headers_bulk_input).h_full(),
                            ))
                            .into_any_element()
                    } else if show_empty_state {
                        centered_content("graphql-headers-empty",
                            self.render_empty_state_content(cx, "No headers yet",
                                "Add a header manually or configure authorization to generate one.")
                                .child(h_flex()
                                    .justify_center()
                                    .gap_2()
                                    .child(
                                        Button::new("gql-headers-empty-add")
                                            .with_variant(ButtonVariant::Primary)
                                            .label(tr("Add header"))
                                            .icon(Icon::new(IconName::Plus).size(px(12.)))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.append_key_value_row(
                                                    KeyValueKind::GraphqlHeaders,
                                                    window,
                                                    cx,
                                                );
                                            })),
                                    )
                                    .child(
                                        Button::new("gql-headers-empty-auth")
                                            .with_variant(ButtonVariant::Secondary)
                                            .label(tr(headers_action_label))
                                            .icon(Icon::new(IconName::ArrowRight).size(px(12.)))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                if !this.graphql.auth_enabled {
                                                    this.set_graphql_auth_enabled(true, cx);
                                                }
                                                this.set_graphql_tab(GraphqlTab::Authorization, cx);
                                            })),
                                    )),
                        ).into_any_element()
                    } else {
                        v_flex()
                            .flex_1()
                            .min_h_0()
                            .overflow_scrollbar()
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
                            .children(self.graphql.headers_editor.rows.iter().enumerate().map(|(ix, row)| {
                                h_flex()
                                    .items_center()
                                    .gap_2()
                                    .px_2()
                                    .child(
                                        Checkbox::new(("kv-enabled", KeyValueKind::GraphqlHeaders as usize * 1000 + ix))
                                            .checked(row.enabled)
                                            .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                                                this.set_key_value_row_enabled(
                                                    KeyValueKind::GraphqlHeaders,
                                                    ix,
                                                    *checked,
                                                    cx,
                                                );
                                            })),
                                    )
                                    .child(gpui_kit::component::input::Textarea::new(&row.key_input).w(px(200.)).min_w(px(160.)))
                                    .child(gpui_kit::component::input::Textarea::new(&row.value_input).flex_1().min_w(px(180.)))
                                    .child(gpui_kit::component::input::Textarea::new(&row.description_input).w(px(200.)).min_w(px(160.)))
                                    .child(
                                        Button::new(("gql-header-remove", ix))
                                            .xsmall()
                                            .ghost()
                                            .icon(Icon::new(IconName::Delete).size(px(12.)))
                                            .accessibility_label(tr("Remove this header")).tooltip(tr("Remove this header"))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.remove_key_value_row(
                                                    KeyValueKind::GraphqlHeaders,
                                                    ix,
                                                    cx,
                                                );
                                            })),
                                    )
                            }))
                            .into_any_element()
                    }),
            )
            .when(has_computed_headers, |this| this.child(
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .child(self.render_fill_box(
                        cx,
                        "Computed headers",
                        if has_computed_headers {
                            v_flex()
                                .gap(WORKSPACE_GAP)
                                .child(
                                    h_flex()
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(cx.theme().muted_foreground)
                                                .child(computed_headers_hint),
                                        )
                                        .child(
                                            Button::new("gql-headers-open-auth")
                                                .xsmall()
                                                .ghost()
                                                .icon(Icon::new(IconName::ArrowRight).size(px(12.)))
                                                .label(tr(headers_action_label))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    if !this.graphql.auth_enabled {
                                                        this.set_graphql_auth_enabled(true, cx);
                                                    }
                                                    this.set_graphql_tab(GraphqlTab::Authorization, cx);
                                                })),
                                        ),
                                )
                                .child(
                                    div()
                                        .h(px(96.))
                                        .child(
                                            DataTable::new(&self.graphql.computed_headers_table)
                                                .bordered(true)
                                                .stripe(false),
                                        ),
                                )
                                .into_any_element()
                        } else {
                            v_flex()
                                .gap(WORKSPACE_GAP)
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(computed_headers_hint),
                                )
                                .child(
                                    Button::new("gql-headers-go-auth")
                                        .xsmall()
                                        .with_variant(ButtonVariant::Secondary)
                                        .icon(Icon::new(IconName::ArrowRight).size(px(12.)))
                                        .label(tr(headers_action_label))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            if !this.graphql.auth_enabled {
                                                this.set_graphql_auth_enabled(true, cx);
                                            }
                                            this.set_graphql_tab(GraphqlTab::Authorization, cx);
                                        })),
                                )
                                .into_any_element()
                        },
                    )),
            ))
    }

    pub(super) fn render_graphql_authorization_tab(&self, cx: &Context<Self>) -> impl IntoElement {
        if let Some(id) = self.current_graphql_draft(cx).request_id {
            if let Some(auth) = self.network_security_settings(&id).authentication {
                let title = match auth { rustman_application::domain::authentication::SessionAuthorization::ApiKey(_) => "Session API key", _ => "Session OAuth 2.0" };
                return v_flex().flex_1().min_h_0().w_full().p(PANEL_PADDING).gap(WORKSPACE_GAP)
                    .child(div().child(title))
                    .child(div().text_sm().whitespace_normal().child(tr("Session authentication overrides legacy authorization. Manage credentials, resource TLS and proxy in Security.")))
                    .child(Button::new("graphql-manage-security").label(tr("Manage security")).on_click(cx.listener(move |this, _, window, cx| this.open_network_security(Some(id.clone()), window, cx))))
                    .into_any_element();
            }
        }
        let auth_kind = graphql_auth_kind_from_select_value(
            self.graphql
                .auth_type_select
                .read(cx)
                .selected_value()
                .copied(),
        );
        let effective_auth_kind = graphql_effective_auth_kind(self.graphql.auth_enabled, auth_kind);
        let (empty_title, empty_subtitle) =
            graphql_auth_empty_state_copy(self.graphql.auth_enabled, auth_kind);
        let auth_status_label = graphql_auth_status_label(self.graphql.auth_enabled, auth_kind);
        let auth_status_color = if !self.graphql.auth_enabled {
            cx.theme().muted_foreground
        } else {
            cx.theme().green
        };
        let (field_label, field_title, helper_header, helper_behavior) = match effective_auth_kind {
            GraphqlAuthKind::Bearer => (
                "Token",
                "Bearer Token",
                "Bearer <token>",
                "Generated automatically on run.",
            ),
            GraphqlAuthKind::Basic => (
                "Credentials",
                "Basic Authentication",
                "Basic <base64 credentials>",
                "Generated automatically from username and password.",
            ),
            GraphqlAuthKind::ApiKey => (
                "API Key",
                "API Key",
                "x-api-key: <value>",
                "Added to request headers on run.",
            ),
            GraphqlAuthKind::None => ("", "", "", ""),
        };

        v_flex()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .gap_2()
            .child(
                self.render_section_header(
                    cx,
                    "Authorization Type",
                    h_flex()
                        .gap_1()
                        .items_center()
                        .when(effective_auth_kind != GraphqlAuthKind::None, |row| row.child(self.reference_toggle("graphql-auth-reference", "Reference", cx)))
                        .when(auth_kind != GraphqlAuthKind::None || !self.graphql.auth_enabled, |row| row.child(
                            gpui_kit::component::tag::Tag::custom(
                                auth_status_color,
                                cx.theme().background,
                                auth_status_color,
                            )
                            .xsmall()
                            .rounded(cx.theme().radius / 2.)
                            .child(tr(auth_status_label)),
                        ))
                        .child(
                            div()
                                .w(px(180.))
                                .h(ui_layout::FORM_CONTROL_HEIGHT)
                                .flex_none()
                                .child(
                                    Select::new(&self.graphql.auth_type_select)
                                        .with_size(FORM_CONTROL_SIZE),
                                ),
                        )
                        .child(
                            Checkbox::new("gql-auth-enabled")
                                .checked(self.graphql.auth_enabled)
                                .label(tr("Enabled"))
                                .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                    this.set_graphql_auth_enabled(*checked, cx);
                                })),
                        )
                        .child(
                            Button::new("gql-auth-docs")
                                .xsmall()
                                .ghost()
                                .icon(Icon::new(IconName::ExternalLink).size(px(14.)))
                                .accessibility_label(tr("Open GraphQL authorization documentation")).tooltip(tr("Open GraphQL authorization documentation"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.open_graphql_docs(cx);
                                })),
                        )
                        .child(
                            Button::new("gql-auth-clear")
                                .xsmall()
                                .ghost()
                                .icon(Icon::new(IconName::Delete).size(px(14.)))
                                .accessibility_label(tr("Clear GraphQL authorization")).tooltip(tr("Clear GraphQL authorization"))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.clear_graphql_authorization(window, cx);
                                })),
                        ),
                ),
            )
            .child(match effective_auth_kind {
                GraphqlAuthKind::None => self
                    .render_empty_state(cx, empty_title, empty_subtitle)
                    .into_any_element(),
                GraphqlAuthKind::Basic | GraphqlAuthKind::Bearer | GraphqlAuthKind::ApiKey => {
                    h_flex()
                        .flex_1()
                        .min_h_0()
                        .items_start()
                        .overflow_hidden()
                        .gap(WORKSPACE_GAP)
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .min_h_0()
                                .h_full()
                                .overflow_y_scrollbar()
                                .child(self.render_fill_box(
                                    cx,
                                    field_title,
                                    v_flex().gap(WORKSPACE_GAP).child(credential_policy::saved_literal_hint()).child(match effective_auth_kind {
                                        GraphqlAuthKind::Basic => h_flex()
                                            .gap(WORKSPACE_GAP)
                                            .items_start()
                                            .child(
                                                v_flex()
                                                    .gap_1()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .text_color(cx.theme().muted_foreground)
                                                            .child(tr("Username")),
                                                    )
                                                    .child(
                                                        Input::new(
                                                            &self.graphql.auth_username_input,
                                                        )
                                                        .cleanable(true)
                                                        .w_full(),
                                                    ),
                                            )
                                            .child(
                                                v_flex()
                                                    .gap_1()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .text_color(cx.theme().muted_foreground)
                                                            .child(tr("Password")),
                                                    )
                                                    .child(
                                                        Input::new(
                                                            &self.graphql.auth_password_input,
                                                        )
                                                        .cleanable(true)
                                                        .mask_toggle()
                                                        .w_full(),
                                                    ),
                                            )
                                            .into_any_element(),
                                        GraphqlAuthKind::Bearer | GraphqlAuthKind::ApiKey => {
                                            v_flex()
                                                .gap_1()
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .text_color(cx.theme().muted_foreground)
                                                        .child(field_label),
                                                )
                                                .child(
                                                    Input::new(&self.graphql.auth_token_input)
                                                        .cleanable(true)
                                                        .w_full(),
                                                )
                                                .into_any_element()
                                        }
                                        GraphqlAuthKind::None => div().into_any_element(),
                                    }),
                                )),
                        )
                        .when(self.disclosures.is_open("graphql-auth-reference"), |row| row.child(
                            v_flex()
                                .w(px(300.))
                                .min_w_0()
                                .flex_shrink_0()
                                .h_full()
                                .min_h_0()
                                .overflow_y_scrollbar()
                                .child(self.render_fill_box(
                                    cx,
                                    "Authorization helper",
                                    // Stack labels above prose in this narrow helper column.
                                    DescriptionList::vertical()
                                        .small()
                                        .columns(1)
                                        .bordered(false)
                                        .item(
                                            "Header",
                                            div()
                                                .min_w_0()
                                                .w_full()
                                                .whitespace_normal()
                                                .child(helper_header)
                                                .into_any_element(),
                                            1,
                                        )
                                        .item(
                                            "Behavior",
                                            div()
                                                .min_w_0()
                                                .w_full()
                                                .whitespace_normal()
                                                .child(helper_behavior)
                                                .into_any_element(),
                                            1,
                                        )
                                        .item(
                                            "Scope",
                                            div()
                                                .min_w_0()
                                                .w_full()
                                                .whitespace_normal()
                                                .child(tr("Active GraphQL request tab."))
                                                .into_any_element(),
                                            1,
                                        ),
                                ))))
                        .into_any_element()
                }
            }).into_any_element()
    }
}
