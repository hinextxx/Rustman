use super::*;
use super::view_state::ViewCollectionNode;
use gpui_kit::component::input::Input;
use gpui_kit::component::label::Label;
use gpui_kit::component::list::ListItem;
use gpui_kit::component::menu::{DropdownMenu, PopupMenuItem};
use gpui_kit::component::Disableable;
use gpui_kit::component::sidebar::{Sidebar, SidebarMenu};

impl RustmanAppView {
    pub(super) fn bind_panel_action_inputs(
        collection: &Entity<InputState>,
        environment: &Entity<InputState>,
        cx: &mut Context<Self>,
    ) {
        cx.subscribe(collection, |this, _, event, cx| {
            if input_event_submits(event) && matches!(this.right_panel.collections_panel_action,
                Some(CollectionsPanelAction::RenameCollection { .. } | CollectionsPanelAction::RenameRequest { .. })) {
                this.confirm_collections_panel_action(cx);
            }
        }).detach();
        cx.subscribe(environment, |this, _, event, cx| {
            if input_event_submits(event) && !matches!(this.right_panel.environment_panel_action,
                None | Some(EnvironmentPanelAction::ConfirmDeleteKey { .. })) {
                this.confirm_environment_panel_action(cx);
            }
        }).detach();
    }
    pub(super) fn render_right_panel(&self, cx: &Context<Self>) -> impl IntoElement {
        if !self.workspace_utilities_visible() {
            return div().into_any_element();
        }

        let panel = match self.right_panel.tab {
            RightSidebarTab::Collections => self.render_collections_panel(cx).into_any_element(),
            RightSidebarTab::History => self.render_history_panel(cx).into_any_element(),
            RightSidebarTab::Env => self.render_env_panel(cx).into_any_element(),
        };

        // Sidebar's built-in item stack is intrinsic-height. Keep its native shell while
        // giving this workspace panel a bounded viewport and its own list scrolling.
        div()
            .relative()
            .w(px(280.))
            .h_full()
            .flex_shrink_0()
            .child(Sidebar::<SidebarMenu>::new("workspace-utilities").side(gpui_kit::component::Side::Right).collapsible(false).w_full())
            .child(div().absolute().inset_0().child(panel))
            .into_any_element()
    }

    pub(super) fn render_collections_panel(&self, cx: &Context<Self>) -> impl IntoElement {
        let has_data = !self.view.collections.is_empty();
        let import_view = cx.entity().clone();

        v_flex()
            .size_full()
            .min_h_0()
            .child(self.render_panel_header(cx, "Collections"))
            .child(
                // Search & Actions
                v_flex()
                    .p_2()
                    .gap_2()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(self.render_search_bar(&self.right_panel.collections_search_input))
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .child(
                                Button::new("col-new")
                                    .ghost()
                                    .icon(Icon::new(IconName::Plus))
                                    .label(tr("New"))
                                    .small()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.queue_gui_intent(
                                            GuiIntent::CreateCollection { parent_id: None },
                                            cx,
                                        );
                                    }))
                            )
                            .child(
                                h_flex()
                                    .gap_1()
                                    .child(
                                        Button::new("col-help")
                                            .ghost()
                                            .xsmall()
                                            .icon(Icon::new(IconName::BookOpen).size(px(14.)))
                                            .accessibility_label(tr("Open collection documentation")).tooltip(tr("Open collection documentation"))
                                            .on_click(|_, _, cx| {
                                                cx.open_url("https://docs.hoppscotch.io/documentation/features/collections");
                                            }),
                                    )
                                    .child(
                                        Button::new("col-import")
                                            .ghost()
                                            .xsmall()
                                            .icon(Icon::new(IconName::File))
                                            .accessibility_label(tr("Collection import and export actions"))
                                            .tooltip(tr("Import or export collections"))
                                            .dropdown_menu_with_anchor(Anchor::TopRight, workspace_menu(self.focus_handle.clone(), move |menu, _, _| {
                                                let postman_view = import_view.clone();
                                                let openapi_view = import_view.clone();
                                                let har_view = import_view.clone();
                                                let curl_view = import_view.clone();
                                                let native_import = import_view.clone();
                                                let workflow_import = import_view.clone();
                                                let native_copies = import_view.clone();
                                                let native_export = import_view.clone();
                                                let runner_reports = import_view.clone();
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
                                                .separator()
                                                .item(PopupMenuItem::new(tr("Import workflow bundle as copies..."))
                                                    .on_click(move |_, _, cx| workflow_import.update(cx, |this, cx| this.prompt_exchange_import(true, true, cx))))
                                                .item(PopupMenuItem::new(tr("Import native (reject conflicts)"))
                                                    .on_click(move |_, _, cx| native_import.update(cx, |this, cx| this.prompt_native_collection_import(false, cx))))
                                                .item(PopupMenuItem::new(tr("Import native as copies"))
                                                    .on_click(move |_, _, cx| native_copies.update(cx, |this, cx| this.prompt_native_collection_import(true, cx))))
                                                .item(PopupMenuItem::new(tr("Export native collections..."))
                                                    .on_click(move |_, window, cx| native_export.update(cx, |this, cx| this.open_native_collection_export(window, cx))))
                                                .separator()
                                                .item(PopupMenuItem::new(tr("Recent collection runs"))
                                                    .on_click(move |_, _, cx| runner_reports.update(cx, |this, cx| { this.queue_gui_intent(GuiIntent::LoadRunnerReports, cx); })))
                                            }))
                                    )
                            )
                    )
            )
            .child(self.render_collections_panel_action_panel(cx))
            .child(
                if has_data {
                    self.render_collections_list(cx).into_any_element()
                } else {
                    self.render_collections_empty_state(cx).into_any_element()
                }
            )
    }

    pub(super) fn render_collections_list(&self, cx: &Context<Self>) -> impl IntoElement {
        let query = self
            .right_panel
            .collections_search_input
            .read(cx)
            .value()
            .trim()
            .to_ascii_lowercase();
        let visible_nodes = filter_collection_nodes(&self.view.collections, &query);
        let searching = !query.is_empty();
        let items = catalog_navigation::visible_collection_rows(&visible_nodes, &self.right_panel.collapsed_collection_ids, searching)
            .into_iter()
            .map(|(node, depth)| self.render_collection_tree_node(cx, node, depth, searching))
            .collect::<Vec<_>>();
        let has_matches = !items.is_empty();

        v_flex()
            .flex_1()
            .min_h_0()
            .id("collections-scroll")
            .overflow_y_scroll()
            .track_scroll(&self.right_panel.collections_scroll)
            .py_1()
            .when(!has_matches, |this| {
                this.child(
                    Label::new(tr("No collections match this search"))
                        .text_sm()
                        .text_color(cx.theme().muted_foreground),
                )
            })
            .children(items)
            .vertical_scrollbar(&self.right_panel.collections_scroll)
    }

    fn render_collection_tree_node(
        &self,
        cx: &Context<Self>,
        node: &ViewCollectionNode,
        depth: usize,
        searching: bool,
    ) -> AnyElement {
        match node {
            ViewCollectionNode::Folder { id, name, children } => {
                let collapsed = !searching
                    && self.right_panel.collapsed_collection_ids.contains(id);
                self.render_collection_list_item(cx, id, name, depth, collapsed, !children.is_empty()).flex_shrink_0().into_any_element()
            }
            ViewCollectionNode::Request { id, name, method } => self
                .render_request_list_item(cx, id, name, method, depth)
                .flex_shrink_0()
                .into_any_element(),
        }
    }

    fn render_collection_list_item(
        &self,
        cx: &Context<Self>,
        collection_id: &str,
        name: &str,
        depth: usize,
        collapsed: bool,
        has_children: bool,
    ) -> ListItem {
        let collapse_view = cx.entity().clone();
        let create_child_view = cx.entity().clone();
        let create_request_view = cx.entity().clone();
        let rename_view = cx.entity().clone();
        let delete_view = cx.entity().clone();
        let duplicate_view = cx.entity().clone();
        let select_view = cx.entity().clone();
        let menu_collection_id = collection_id.to_string();
        let collapse_collection_id = collection_id.to_string();
        let selected = self.snapshot.sidebar.selected_collection_id.as_deref()
            == Some(collection_id);
        let label = name.to_string();
        let selected_collection_id = collection_id.to_string();
        let indentation = px(8. + depth as f32 * 16.);

        navigation_list_item(
            gpui_kit::ElementId::Name(format!("collection-{collection_id}").into()),
            cx.theme(),
        )
        .selected(selected)
        .pl(indentation)
        .pr_2()
        .py_1()
        .on_click(move |_, _, cx| {
            select_view.update(cx, |this, cx| {
                this.queue_gui_intent(
                    GuiIntent::SelectCollection {
                        collection_id: selected_collection_id.clone(),
                    },
                    cx,
                );
            });
        })
        .child(
            h_flex()
                .items_center()
                .gap_1()
                .w_full()
                .child(
                    Button::new(gpui_kit::ElementId::Name(
                        format!("collection-collapse-{collection_id}").into(),
                    ))
                    .xsmall()
                    .ghost()
                    .icon(
                        Icon::new(if collapsed {
                            IconName::ChevronRight
                        } else {
                            IconName::ChevronDown
                        })
                        .size(px(12.)),
                    )
                    .disabled(!has_children)
                    .accessibility_label(if collapsed { tr("Expand collection") } else { tr("Collapse collection") })
                    .tooltip(if collapsed { tr("Expand") } else { tr("Collapse") })
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        collapse_view.update(cx, |this, cx| {
                            if !this
                                .right_panel
                                .collapsed_collection_ids
                                .insert(collapse_collection_id.clone())
                            {
                                this.right_panel
                                    .collapsed_collection_ids
                                    .remove(&collapse_collection_id);
                            }
                            cx.notify();
                        });
                    }),
                )
                .child(Icon::new(IconName::FolderClosed).size(px(14.)))
                .child(
                    div().flex_1().min_w_0().child(
                        Label::new(label.clone())
                            .text_sm()
                            .truncate()
                            .text_color(cx.theme().foreground),
                    ),
                )
                .child(
                    Button::new(gpui_kit::ElementId::Name(
                        format!("collection-menu-{collection_id}").into(),
                    ))
                    .xsmall()
                    .ghost()
                    .icon(Icon::new(IconName::Ellipsis).size(px(14.)))
                    .accessibility_label(format!("Actions for collection {label}"))
                    .tooltip(tr("Collection actions"))
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .dropdown_menu_with_anchor(Anchor::TopRight, workspace_menu(self.focus_handle.clone(), move |menu, _, _| {
                        let rename_view = rename_view.clone();
                        let delete_view = delete_view.clone();
                        let duplicate_view = duplicate_view.clone();
                        let create_child_view = create_child_view.clone();
                        let create_request_view = create_request_view.clone();
                        let collection_id_for_child = menu_collection_id.clone();
                        let collection_id_for_request = menu_collection_id.clone();
                        let collection_id_for_rename = menu_collection_id.clone();
                        let collection_id_for_duplicate = menu_collection_id.clone();
                        let collection_id_for_delete = menu_collection_id.clone();
                        let label_for_rename = label.clone();
                        let move_view = rename_view.clone();
                        let move_id = menu_collection_id.clone();
                        let runner_view = rename_view.clone();
                        let runner_collection = menu_collection_id.clone();
                        let defaults_view = rename_view.clone();
                        let defaults_collection = menu_collection_id.clone();
                        let notes_view = rename_view.clone();
                        let notes_id = menu_collection_id.clone();
                        menu.item(PopupMenuItem::new(tr("Run collection")).icon(IconName::ArrowRight)
                            .on_click(move |_, _, cx| { runner_view.update(cx, |this, cx| {
                                this.queue_gui_intent(GuiIntent::LoadRunner { collection_id: runner_collection.clone() }, cx);
                            }); }))
                        .item(PopupMenuItem::new(tr("Notes...")).icon(IconName::BookOpen).on_click(move |_, window, cx| {
                            notes_view.update(cx, |this, cx| this.open_collection_notes(&notes_id, window, cx));
                        }))
                        .item(PopupMenuItem::new(tr("HTTP defaults...")).icon(IconName::Settings2).on_click(move |_, window, cx| {
                            defaults_view.update(cx, |this, cx| this.open_collection_http_defaults(&defaults_collection, window, cx));
                        }))
                        .separator().item(
                            PopupMenuItem::new(tr("New request"))
                                .icon(IconName::File)
                                .on_click(move |_, _, cx| {
                                    create_request_view.update(cx, |this, cx| {
                                        this.queue_gui_intents(
                                            [
                                                GuiIntent::SelectCollection {
                                                    collection_id: collection_id_for_request
                                                        .clone(),
                                                },
                                                GuiIntent::CreateRequest,
                                            ],
                                            cx,
                                        );
                                    });
                                }),
                        )
                        .item(
                            PopupMenuItem::new(tr("New subcollection"))
                                .icon(IconName::FolderOpen)
                                .on_click(move |_, _, cx| {
                                    create_child_view.update(cx, |this, cx| {
                                        this.right_panel
                                            .collapsed_collection_ids
                                            .remove(&collection_id_for_child);
                                        this.queue_gui_intent(
                                            GuiIntent::CreateCollection {
                                                parent_id: Some(collection_id_for_child.clone()),
                                            },
                                            cx,
                                        );
                                    });
                                }),
                        )
                        .separator()
                        .item(
                            PopupMenuItem::new(tr("Rename"))
                                .icon(IconName::Settings2)
                                .on_click(move |_, window, cx| {
                                    rename_view.update(cx, |this, cx| {
                                        this.start_rename_collection(
                                            collection_id_for_rename.clone(),
                                            label_for_rename.clone(),
                                            window,
                                            cx,
                                        );
                                    });
                                }),
                        )
                        .item(PopupMenuItem::new(tr("Move to...")).icon(IconName::FolderOpen)
                            .on_click(move |_, window, cx| move_view.update(cx, |this, cx| {
                                this.open_move_saved_item(&move_id, true, window, cx);
                            })))
                        .item(
                            PopupMenuItem::new(tr("Duplicate"))
                                .icon(IconName::Copy)
                                .on_click(move |_, _, cx| {
                                    duplicate_view.update(cx, |this, cx| {
                                        if this.queue_gui_intent(
                                            GuiIntent::DuplicateCollection {
                                                collection_id: collection_id_for_duplicate.clone(),
                                            },
                                            cx,
                                        ) {
                                            this.remap_request_variables_after_collection_duplicate(
                                                &collection_id_for_duplicate,
                                                cx,
                                            );
                                        }
                                    });
                                }),
                        )
                        .separator()
                        .item(
                            PopupMenuItem::new(tr("Delete"))
                                .icon(IconName::Delete)
                                .on_click(move |_, _, cx| {
                                    delete_view.update(cx, |this, cx| {
                                        this.start_delete_collection(
                                            collection_id_for_delete.clone(),
                                            cx,
                                        );
                                    });
                                }),
                        )
                    })),
                ),
        )
    }

    fn render_request_list_item(
        &self,
        cx: &Context<Self>,
        request_id: &str,
        name: &str,
        method: &str,
        depth: usize,
    ) -> ListItem {
        let rename_view = cx.entity().clone();
        let delete_view = cx.entity().clone();
        let duplicate_view = cx.entity().clone();
        let select_view = cx.entity().clone();
        let menu_request_id = request_id.to_string();
        let menu_request_name = name.to_string();
        let selected_request_id = request_id.to_string();
        let selected = self.snapshot.sidebar.selected_request_id.as_deref() == Some(request_id);
        let color = match method {
            "GET" => cx.theme().green,
            "POST" => cx.theme().blue,
            "PUT" => cx.theme().yellow,
            "DELETE" => cx.theme().red,
            _ => cx.theme().foreground,
        };
        let indentation = px(8. + depth as f32 * 16.);

        navigation_list_item(
            gpui_kit::ElementId::Name(format!("request-{request_id}").into()),
            cx.theme(),
        )
        .selected(selected)
        .pl(indentation)
        .pr_2()
        .py_1()
        .on_click(move |_, _, cx| {
            select_view.update(cx, |this, cx| {
                this.select_request_id(selected_request_id.clone(), cx);
            });
        })
        .child(
            h_flex()
                .items_center()
                .gap_2()
                .w_full()
                .child(
                    gpui_kit::component::tag::Tag::custom(
                        color,
                        cx.theme().background,
                        color,
                    )
                    .xsmall()
                    .rounded(cx.theme().radius / 2.)
                    .child(method.to_string()),
                )
                .child(
                    div().flex_1().min_w_0().child(
                        Label::new(name.to_string())
                            .text_sm()
                            .text_color(cx.theme().foreground),
                    ),
                )
                .child(
                    Button::new(gpui_kit::ElementId::Name(
                        format!("request-menu-{request_id}").into(),
                    ))
                    .xsmall()
                    .ghost()
                    .icon(Icon::new(IconName::Ellipsis).size(px(14.)))
                    .accessibility_label(format!("Actions for request {name}"))
                    .tooltip(tr("Request actions"))
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .dropdown_menu_with_anchor(Anchor::TopRight, workspace_menu(self.focus_handle.clone(), move |menu, _, _| {
                        let rename_view = rename_view.clone();
                        let delete_view = delete_view.clone();
                        let duplicate_view = duplicate_view.clone();
                        let move_view = rename_view.clone();
                        let move_id = menu_request_id.clone();
                        let request_id_for_rename = menu_request_id.clone();
                        let request_id_for_duplicate = menu_request_id.clone();
                        let request_id_for_delete = menu_request_id.clone();
                        let name_for_rename = menu_request_name.clone();
                        let notes_view = rename_view.clone();
                        let notes_id = menu_request_id.clone();
                        menu.item(PopupMenuItem::new(tr("Notes...")).icon(IconName::BookOpen).on_click(move |_, window, cx| {
                            notes_view.update(cx, |this, cx| this.open_request_notes(&notes_id, window, cx));
                        })).item(
                            PopupMenuItem::new(tr("Rename"))
                                .icon(IconName::Settings2)
                                .on_click(move |_, window, cx| {
                                    rename_view.update(cx, |this, cx| {
                                        this.start_rename_request(
                                            request_id_for_rename.clone(),
                                            name_for_rename.clone(),
                                            window,
                                            cx,
                                        );
                                    });
                                }),
                        )
                        .item(PopupMenuItem::new(tr("Move to...")).icon(IconName::FolderOpen)
                            .on_click(move |_, window, cx| move_view.update(cx, |this, cx| {
                                this.open_move_saved_item(&move_id, false, window, cx);
                            })))
                        .item(
                            PopupMenuItem::new(tr("Duplicate"))
                                .icon(IconName::Copy)
                                .on_click(move |_, _, cx| {
                                    duplicate_view.update(cx, |this, cx| {
                                        if this.queue_gui_intent(
                                            GuiIntent::DuplicateRequest {
                                                request_id: request_id_for_duplicate.clone(),
                                            },
                                            cx,
                                        ) {
                                            this.remap_request_variables_after_request_duplicate(
                                                &request_id_for_duplicate,
                                                cx,
                                            );
                                        }
                                    });
                                }),
                        )
                        .separator()
                        .item(
                            PopupMenuItem::new(tr("Delete"))
                                .icon(IconName::Delete)
                                .on_click(move |_, _, cx| {
                                    delete_view.update(cx, |this, cx| {
                                        this.start_delete_request(
                                            request_id_for_delete.clone(),
                                            cx,
                                        );
                                    });
                                }),
                        )
                    })),
                ),
        )
    }

    fn render_collections_panel_action_panel(&self, cx: &Context<Self>) -> AnyElement {
        let Some(action) = self.right_panel.collections_panel_action.clone() else {
            return div().into_any_element();
        };

        let title = match action {
            CollectionsPanelAction::RenameCollection { .. } => "Rename collection",
            CollectionsPanelAction::RenameRequest { .. } => "Rename request",
        };

        v_flex()
            .capture_action(cx.listener(|this, _: &gpui_kit::component::input::Escape, _, cx| {
                this.cancel_collections_panel_action(cx);
                cx.stop_propagation();
            }))
            .p_2()
            .gap_2()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                self.render_fill_box(
                    cx,
                    title,
                    v_flex()
                        .gap_2()
                        .child(Input::new(&self.right_panel.collections_panel_action_input).w_full())
                        .child(
                            h_flex()
                                .gap_2()
                                .justify_end()
                                .child(
                                    Button::new("collection-action-cancel").with_size(FORM_CONTROL_SIZE)
                                        .ghost()
                                        .label(tr("Cancel"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.cancel_collections_panel_action(cx);
                                        })),
                                )
                                .child(
                                    Button::new("collection-action-confirm").with_size(FORM_CONTROL_SIZE)
                                        .primary()
                                        .label(tr("Save"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.confirm_collections_panel_action(cx);
                                        })),
                                ),
                        ),
                ),
            )
            .into_any_element()
    }

    fn start_rename_collection(
        &mut self,
        collection_id: String,
        current_name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.right_panel.collections_panel_action = Some(CollectionsPanelAction::RenameCollection {
            collection_id,
        });
        self.right_panel
            .collections_panel_action_input
            .update(cx, |state, cx| {
                state.set_value(current_name, window, cx);
                state.focus(window, cx);
            });
        cx.notify();
    }

    fn start_delete_collection(
        &mut self,
        collection_id: String,
        cx: &mut Context<Self>,
    ) {
        if let Ok(id) = collection_id.parse() { self.open_catalog_delete(rustman_application::domain::catalog::Member::Collection { id }, cx); }
    }

    fn start_rename_request(
        &mut self,
        request_id: String,
        current_name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.right_panel.collections_panel_action = Some(CollectionsPanelAction::RenameRequest {
            request_id,
        });
        self.right_panel
            .collections_panel_action_input
            .update(cx, |state, cx| {
                state.set_value(current_name, window, cx);
                state.focus(window, cx);
            });
        cx.notify();
    }

    fn start_delete_request(
        &mut self,
        request_id: String,
        cx: &mut Context<Self>,
    ) {
        if let Ok(id) = request_id.parse() { self.open_catalog_delete(rustman_application::domain::catalog::Member::Request { id }, cx); }
    }

    fn cancel_collections_panel_action(&mut self, cx: &mut Context<Self>) {
        self.right_panel.collections_panel_action = None;
        self.restore_workspace_focus(cx);
        cx.notify();
    }

    fn confirm_collections_panel_action(&mut self, cx: &mut Context<Self>) {
        let Some(action) = self.right_panel.collections_panel_action.clone() else {
            return;
        };

        let queued = match action {
            CollectionsPanelAction::RenameCollection { collection_id, .. } => {
                let name = self
                    .right_panel
                    .collections_panel_action_input
                    .read(cx)
                    .value()
                    .to_string();
                self.queue_gui_intent(
                    GuiIntent::RenameCollection {
                        collection_id,
                        name,
                    },
                    cx,
                )
            }
            CollectionsPanelAction::RenameRequest { request_id, .. } => {
                let name = self
                    .right_panel
                    .collections_panel_action_input
                    .read(cx)
                    .value()
                    .to_string();
                self.queue_gui_intent(
                    GuiIntent::RenameRequest { request_id, name },
                    cx,
                )
            }

        };

        if queued {
            self.right_panel.collections_panel_action = None;
            self.restore_workspace_focus(cx);
            cx.notify();
        }
    }

    // 4.2 History Panel
    pub(super) fn render_history_panel(&self, cx: &Context<Self>) -> impl IntoElement {
        let has_data = self.right_panel.history_browser.page.total > 0;

        v_flex()
            .size_full()
            .min_h_0()
            .child(self.render_panel_header(cx, "History"))
            .child(
                // Search & Actions
                h_flex()
                    .p_2()
                    .gap_2()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(self.render_search_bar(&self.right_panel.history_search_input))
                    .child(
                        Button::new("hist-help")
                            .xsmall()
                            .ghost()
                            .icon(Icon::new(IconName::BookOpen).size(px(14.)))
                            .tooltip(tr("Open history documentation"))
                            .accessibility_label(tr("Open history documentation"))
                            .on_click(|_, _, cx| {
                                cx.open_url("https://docs.hoppscotch.io/documentation/features/history");
                            }),
                    )
                    .child(
                        Button::new("hist-filter")
                            .xsmall()
                            .ghost()
                            .selected(self.right_panel.history_starred_only)
                            .icon(Icon::new(IconName::SortDescending).size(px(14.)))
                            .tooltip(if self.right_panel.history_starred_only {
                                tr("Show all history")
                            } else {
                                tr("Show starred history")
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.right_panel.history_starred_only =
                                    !this.right_panel.history_starred_only;
                                this.right_panel.history_browser.filter.starred_only = this.right_panel.history_starred_only;
                                this.reset_history_page(cx);
                            })),
                    )
                    .child(
                        Button::new("hist-trash")
                            .xsmall()
                            .ghost()
                            .icon(Icon::new(IconName::Delete).size(px(14.)))
                            .disabled(!has_data)
                            .tooltip(tr("Review History cleanup"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.open_history_delete(rustman_application::history::HistoryDeleteScope::Filtered(this.right_panel.history_browser.filter.clone()), cx);
                            })),
                    )
            )
            .child(self.render_history_controls(cx))
            .child(self.render_history_list(cx))
            .child(self.render_history_pagination(cx))
    }

    pub(super) fn render_history_list(&self, cx: &Context<Self>) -> impl IntoElement {
        let query = self
            .right_panel
            .history_search_input
            .read(cx)
            .value()
            .trim()
            .to_ascii_lowercase();
        let starred_only = self.right_panel.history_starred_only;
        let groups = &self.view.history_groups;
        let has_matches = !groups.is_empty();

        v_flex()
            .flex_1()
            .min_h_0()
            .overflow_y_scrollbar()
            .p(PANEL_PADDING)
            .when(!has_matches, |this| {
                this.child(
                    Label::new(self.right_panel.history_browser.error.clone().unwrap_or_else(|| history_no_matches_message(&query, starred_only).into()))
                        .text_sm()
                        .text_color(cx.theme().muted_foreground),
                )
            })
            .children(groups.iter().map(|group| self.render_history_group_items(cx, &group.label, &group.items).into_any_element()))
    }

    pub(super) fn render_history_item(
        &self,
        cx: &Context<Self>,
        item: &ViewHistoryItem,
        color: Hsla,
    ) -> impl IntoElement {
        let inspect_view = cx.entity().clone();
        let star_view = cx.entity().clone();
        let delete_view = cx.entity().clone();
        let inspect_id = item.id.clone();
        let star_id = item.id.clone();
        let delete_id = item.id.clone();
        let metadata = history_metadata_label(item.status_code.as_deref(), item.duration.as_deref());
        let name = self.right_panel.history_browser.page.items.iter().find(|row| row.id.to_string() == item.id).map(|row| row.name.clone()).unwrap_or_else(|| tr("Recorded request").into());
        let display_url = compact_history_url(&item.url, 25);
        navigation_list_item(gpui_kit::ElementId::Name(format!("history-{}", item.id).into()), cx.theme())
            .w_full()
            .px_2()
            .py_2()
            .on_click(move |_, _, cx| {
                inspect_view.update(cx, |this, cx| this.open_history_inspection(inspect_id.clone(), cx));
            })
            .child(
                v_flex()
                    .w_full()
                    .gap_1()
                    .child(div().text_sm().truncate().child(name))
                    .child(
                        h_flex()
                            .items_center()
                            .gap_2()
                            .w_full()
                            .child(self.render_method_pill(cx, &item.method, color))
                            .child(div().flex_1())
                            .child(
                                Button::new(gpui_kit::ElementId::Name(
                                    format!("history-star-{}", item.id).into(),
                                ))
                                .xsmall()
                                .ghost()
                                .selected(item.starred)
                                .icon(Icon::new(IconName::Star).size(px(14.)))
                                .tooltip(if item.starred { tr("Unstar") } else { tr("Star") })
                                .on_click(move |_, _, cx| {
                                    cx.stop_propagation();
                                    star_view.update(cx, |this, cx| {
                                        this.queue_gui_intent(
                                            GuiIntent::ToggleHistoryStar {
                                                history_id: star_id.clone(),
                                            },
                                            cx,
                                        );
                                    });
                                }),
                            )
                            .child(
                                Button::new(gpui_kit::ElementId::Name(
                                    format!("history-menu-{}", item.id).into(),
                                ))
                                .xsmall()
                                .ghost()
                                .icon(Icon::new(IconName::Ellipsis).size(px(14.)))
                                .on_click(|_, _, cx| cx.stop_propagation())
                                .dropdown_menu_with_anchor(Anchor::TopRight, workspace_menu(self.focus_handle.clone(), move |menu, _, _| {
                                    let delete_view = delete_view.clone();
                                    let history_id = delete_id.clone();
                                    menu.item(
                                        PopupMenuItem::new(tr("Delete"))
                                            .icon(IconName::Delete)
                                            .on_click(move |_, _, cx| {
                                                delete_view.update(cx, |this, cx| {
                                                    if let Ok(id) = history_id.parse() {
                                                        this.open_history_delete(rustman_application::history::HistoryDeleteScope::Selected(vec![id]), cx);
                                                    }
                                                });
                                            }),
                                    )
                                })),
                            ),
                    )
                    .child(
                        Label::new(display_url)
                            .text_sm()
                            .text_color(cx.theme().foreground),
                    )
                    .when(!metadata.is_empty(), |this| {
                        this.child(
                            Label::new(metadata.clone())
                                .text_xs()
                                .text_color(cx.theme().muted_foreground),
                        )
                    }),
            )
    }

    pub(super) fn render_env_panel(&self, cx: &Context<Self>) -> impl IntoElement {
        let has_data = !self.view.environments.is_empty();

        v_flex()
            .size_full()
            .min_h_0()
            .child(self.render_panel_header(cx, "Environments"))
            .child(
                // Search & Actions
                v_flex()
                    .p_2()
                    .gap_2()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(self.render_search_bar(&self.right_panel.env_search_input))
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .child(
                                Button::new("env-new")
                                    .ghost()
                                    .icon(Icon::new(IconName::Plus))
                                    .label(tr("New"))
                                    .small()
                                    .tooltip(tr("Create environment"))
                                    .accessibility_label(tr("Create environment"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.start_create_environment(window, cx);
                                    }))
                            )
                            .child(
                                h_flex()
                                    .gap_1()
                                    .child(
                                        Button::new("env-help")
                                            .ghost()
                                            .xsmall()
                                            .icon(Icon::new(IconName::BookOpen).size(px(14.)))
                                            .tooltip(tr("Open environment documentation"))
                                            .accessibility_label(tr("Open environment documentation"))
                                            .on_click(|_, _, cx| {
                                                cx.open_url("https://docs.hoppscotch.io/documentation/features/environments");
                                            }),
                                    )
                                    .child(
                                        Button::new("env-import")
                                            .ghost()
                                            .xsmall()
                                            .icon(Icon::new(IconName::File))
                                            .tooltip(tr("Import a Postman environment"))
                                            .accessibility_label(tr("Import a Postman environment"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.prompt_for_import(
                                                    GuiImportSource::PostmanEnvironment,
                                                    cx,
                                                );
                                            }))
                                    )
                            )
                    )
            )
            .child(self.render_environment_panel_action_panel(cx))
            .when(self.view.selected_environment_id.is_none() && has_data, |panel| {
                panel.child(Label::new(tr("No active environment")).text_xs()
                    .text_color(cx.theme().muted_foreground).px_2().py_1())
            })
            .child(
                if has_data {
                    self.render_env_list(cx).into_any_element()
                } else {
                    self.render_environments_empty_state(cx).into_any_element()
                }
            )
    }

    pub(super) fn render_env_list(&self, cx: &Context<Self>) -> impl IntoElement {
        let selected_id = self.view.selected_environment_id.as_deref();
        let query = self
            .right_panel
            .env_search_input
            .read(cx)
            .value()
            .trim()
            .to_ascii_lowercase();
        let environments = self
            .view
            .environments
            .iter()
            .filter(|env| environment_matches_query(env, &query))
            .collect::<Vec<_>>();
        let has_matches = !environments.is_empty();

        v_flex()
            .flex_1()
            .min_h_0()
            .overflow_y_scrollbar()
            .p(PANEL_PADDING)
            .gap_2()
            .when(!has_matches, |this| {
                this.child(
                    Label::new(tr("No environments match this search"))
                        .text_sm()
                        .text_color(cx.theme().muted_foreground),
                )
            })
            .children(environments.into_iter().map(|env| {
                self.render_env_item(cx, env, selected_id == Some(env.id.as_str()), &query)
                    .into_any_element()
            }))
    }

    pub(super) fn render_env_item(
        &self,
        cx: &Context<Self>,
        env: &ViewEnvironment,
        is_selected: bool,
        query: &str,
    ) -> impl IntoElement {
        let env_id = env.id.clone();
        let select_env_id = env.id.clone();
        let add_env_id = env.id.clone();
        let select_view = cx.entity().clone();
        let select_button_view = select_view.clone();
        let select_button_id = env.id.clone();
        let create_view = cx.entity().clone();
        let rename_view = cx.entity().clone();
        let delete_view = cx.entity().clone();
        let environment_name = env.name.clone();
        let edit_env_id = env.id.clone();
        navigation_list_item(gpui_kit::ElementId::Name(format!("env-{}", env.id).into()), cx.theme())
            .selected(is_selected)
            .p_2()
            .child(
                v_flex()
                    .gap_2()
                    .child(
                        h_flex()
                            .items_center()
                            .w_full()
                            .gap_2()
                            .child(Icon::new(IconName::Globe).size(px(14.)).text_color(cx.theme().green))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        Button::new(ElementId::Name(format!("env-select-{}", env.id).into()))
                                            .xsmall().ghost().w_full().justify_start().label(env.name.clone())
                                            .accessibility_label(format!("Select environment {}", env.name))
                                            .on_click(move |_, _, cx| {
                                                cx.stop_propagation();
                                                select_button_view.update(cx, |this, cx| {
                                                    this.queue_gui_intent(GuiIntent::SelectEnvironment { environment_id: select_button_id.clone() }, cx);
                                                });
                                            }),
                                    ),
                            )
                            .child(
                                Label::new(format!("{} vars", env.values.len()))
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground),
                            )
                            .child(Button::new(gpui_kit::ElementId::Name(format!("env-editor-{env_id}").into()))
                                .xsmall().ghost().label(tr("Edit")).tooltip(tr("Edit environment variables as a table"))
                                .accessibility_label(format!("Edit environment {}", env.name))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.open_environment_editor(edit_env_id.clone(), window, cx);
                                })))
                            .child(
                                Button::new(gpui_kit::ElementId::Name(format!("env-menu-{env_id}").into()))
                                    .xsmall()
                                    .ghost()
                                    .icon(Icon::new(IconName::Ellipsis).size(px(14.)))
                                    .accessibility_label(format!("Actions for environment {}", env.name))
                                    .tooltip(tr("Environment actions"))
                                    .on_click(|_, _, cx| cx.stop_propagation())
                                    .dropdown_menu_with_anchor(Anchor::TopRight, workspace_menu(self.focus_handle.clone(), move |menu, _, _| {
                                        let create_env_id = add_env_id.clone();
                                        let create_view = create_view.clone();
                                        let rename_environment_id = env_id.clone();
                                        let delete_environment_id = env_id.clone();
                                        let rename_environment_name = environment_name.clone();
                                        let delete_environment_name = environment_name.clone();
                                        let rename_view = rename_view.clone();
                                        let delete_view = delete_view.clone();
                                        menu.item(
                                            PopupMenuItem::new(tr("Add variable"))
                                                .icon(IconName::Plus)
                                                .on_click(move |_, _, cx| {
                                                    create_view.update(cx, |this, cx| {
                                                        this.queue_gui_intent(
                                                            GuiIntent::CreateEnvironmentKey {
                                                                environment_id: create_env_id.clone(),
                                                            },
                                                            cx,
                                                        );
                                                    });
                                                }),
                                        )
                                        .separator()
                                        .item(
                                            PopupMenuItem::new(tr("Rename environment"))
                                                .icon(IconName::Settings2)
                                                .on_click(move |_, window, cx| {
                                                    rename_view.update(cx, |this, cx| {
                                                        this.start_rename_environment(
                                                            rename_environment_id.clone(),
                                                            rename_environment_name.clone(),
                                                            window,
                                                            cx,
                                                        );
                                                    });
                                                }),
                                        )
                                        .item(
                                            PopupMenuItem::new(tr("Delete environment"))
                                                .icon(IconName::Delete)
                                                .on_click(move |_, _, cx| {
                                                    delete_view.update(cx, |this, cx| {
                                                        this.start_delete_environment(
                                                            delete_environment_id.clone(),
                                                            delete_environment_name.clone(),
                                                            cx,
                                                        );
                                                    });
                                                }),
                                        )
                                    })),
                            ),
                    )
                    .when(is_selected || !query.is_empty(), |this| {
                        this.child(self.render_env_values(cx, env, query))
                    }),
            )
            .on_click(move |_, _, cx| {
                select_view.update(cx, |this, cx| {
                    this.queue_gui_intent(
                        GuiIntent::SelectEnvironment {
                            environment_id: select_env_id.clone(),
                        },
                        cx,
                    );
                });
            })
    }

    fn render_env_values(
        &self,
        cx: &Context<Self>,
        env: &ViewEnvironment,
        query: &str,
    ) -> impl IntoElement {
        let env_id = env.id.clone();
        let environment_matches = env.name.to_ascii_lowercase().contains(query);
        let values = env
            .values
            .iter()
            .filter(|value| {
                query.is_empty()
                    || environment_matches
                    || environment_value_matches_query(value, query)
            })
            .collect::<Vec<_>>();
        let has_values = !values.is_empty();

        v_flex()
            .gap_2()
            .pl_5()
            .pt_2()
            .border_t_1()
            .border_color(cx.theme().border)
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .child(
                        Label::new(tr("Variables"))
                            .text_xs()
                            .text_color(cx.theme().muted_foreground),
                    )
                    .child(
                        Button::new(gpui_kit::ElementId::Name(format!("env-add-{env_id}").into()))
                            .ghost()
                            .xsmall()
                            .icon(Icon::new(IconName::Plus))
                            .label(tr("Add"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.queue_gui_intent(
                                    GuiIntent::CreateEnvironmentKey {
                                        environment_id: env_id.clone(),
                                    },
                                    cx,
                                );
                            })),
                    ),
            )
            .when(!has_values, |this| {
                this.child(
                    Label::new(if env.values.is_empty() {
                        tr("No variables yet")
                    } else {
                        tr("No variables match this search")
                    })
                        .text_xs()
                        .text_color(cx.theme().muted_foreground),
                )
            })
            .children(values.into_iter().map(|value| {
                self.render_env_value_row(cx, value).into_any_element()
            }))
    }

    fn render_env_value_row(
        &self,
        cx: &Context<Self>,
        value: &ViewEnvironmentValue,
    ) -> impl IntoElement {
        let enabled = self.snapshot.environment_documents.values()
            .flat_map(|environment| &environment.value.entries)
            .find(|entry| entry.id.to_string() == value.id).is_none_or(|entry| entry.enabled);
        let key_id = value.id.clone();
        let key_for_menu = value.key.clone();
        let value_for_menu = value.value.clone();
        let rename_view = cx.entity().clone();
        let set_value_view = cx.entity().clone();
        let delete_view = cx.entity().clone();

        h_flex()
            .items_center()
            .gap_2()
            .px_2()
            .py_1()
            .rounded(cx.theme().radius)
            .bg(cx.theme().background)
            .border_1()
            .border_color(cx.theme().border)
            .child(
                div()
                    .w(px(92.))
                    .min_w_0()
                    .truncate()
                    .child(
                        Label::new(if enabled { value.key.clone() } else { format!("{} (disabled)", value.key) })
                            .text_xs()
                            .text_color(cx.theme().foreground),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(
                        Label::new(value.value.clone())
                            .text_xs()
                            .text_color(cx.theme().muted_foreground),
                    ),
            )
            .child(
                Button::new(gpui_kit::ElementId::Name(format!("env-key-menu-{key_id}").into()))
                    .ghost()
                    .xsmall()
                    .icon(Icon::new(IconName::Ellipsis).size(px(14.)))
                    .accessibility_label(format!("Actions for variable {}", value.key))
                    .tooltip(tr("Variable actions"))
                    .dropdown_menu_with_anchor(Anchor::TopRight, workspace_menu(self.focus_handle.clone(), move |menu, _, _| {
                        let key_id_for_rename = key_id.clone();
                        let key_id_for_value = key_id.clone();
                        let key_id_for_delete = key_id.clone();
                        let key_for_rename = key_for_menu.clone();
                        let key_for_value = key_for_menu.clone();
                        let key_for_delete = key_for_menu.clone();
                        let value_for_value = value_for_menu.clone();
                        let rename_view = rename_view.clone();
                        let set_value_view = set_value_view.clone();
                        let delete_view = delete_view.clone();

                        menu.item(
                            PopupMenuItem::new(tr("Rename"))
                                .icon(IconName::Settings2)
                                .on_click(move |_, window, cx| {
                                    rename_view.update(cx, |this, cx| {
                                        this.start_rename_environment_key(
                                            key_id_for_rename.clone(),
                                            key_for_rename.clone(),
                                            window,
                                            cx,
                                        );
                                    });
                                }),
                        )
                        .item(
                            PopupMenuItem::new(tr("Set value"))
                                .icon(IconName::Settings)
                                .on_click(move |_, window, cx| {
                                    set_value_view.update(cx, |this, cx| {
                                        this.start_set_environment_value(
                                            key_id_for_value.clone(),
                                            key_for_value.clone(),
                                            value_for_value.clone(),
                                            window,
                                            cx,
                                        );
                                    });
                                }),
                        )
                        .separator()
                        .item(
                            PopupMenuItem::new(tr("Delete"))
                                .icon(IconName::Delete)
                                .on_click(move |_, _, cx| {
                                    delete_view.update(cx, |this, cx| {
                                        this.start_delete_environment_key(
                                            key_id_for_delete.clone(),
                                            key_for_delete.clone(),
                                            cx,
                                        );
                                    });
                                }),
                        )
                    })),
            )
    }

    fn render_environment_panel_action_panel(&self, cx: &Context<Self>) -> AnyElement {
        let Some(action) = self.right_panel.environment_panel_action.clone() else {
            return div().into_any_element();
        };

        let (title, detail, primary_label, primary_variant) = match action {
            EnvironmentPanelAction::CreateEnvironment => (
                "Create environment",
                String::new(),
                "Create",
                ButtonVariant::Primary,
            ),
            EnvironmentPanelAction::RenameEnvironment { ref current_name, .. } => (
                "Rename environment",
                current_name.clone(),
                "Save",
                ButtonVariant::Primary,
            ),
            EnvironmentPanelAction::ConfirmDeleteEnvironment { ref current_name, .. } => (
                "Delete environment",
                current_name.clone(),
                "Delete",
                ButtonVariant::Danger,
            ),
            EnvironmentPanelAction::RenameKey { ref current_key, .. } => (
                "Rename variable",
                current_key.clone(),
                "Save",
                ButtonVariant::Primary,
            ),
            EnvironmentPanelAction::SetValue {
                ref current_key,
                ref current_value,
                ..
            } => (
                "Set variable value",
                format!("{current_key} = {current_value}"),
                "Save",
                ButtonVariant::Primary,
            ),
            EnvironmentPanelAction::ConfirmDeleteKey { ref current_key, .. } => (
                "Delete variable",
                current_key.clone(),
                "Delete",
                ButtonVariant::Danger,
            ),
        };

        v_flex()
            .capture_action(cx.listener(|this, _: &gpui_kit::component::input::Escape, _, cx| {
                this.cancel_environment_panel_action(cx);
                cx.stop_propagation();
            }))
            .p_2()
            .gap_2()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                self.render_fill_box(
                    cx,
                    title,
                    v_flex()
                        .gap_2()
                        .child(match action {
                            EnvironmentPanelAction::CreateEnvironment
                            | EnvironmentPanelAction::RenameEnvironment { .. }
                            | EnvironmentPanelAction::RenameKey { .. }
                            | EnvironmentPanelAction::SetValue { .. } => {
                                Input::new(&self.right_panel.environment_panel_action_input)
                                    .w_full()
                                    .into_any_element()
                            }
                            EnvironmentPanelAction::ConfirmDeleteEnvironment { .. }
                            | EnvironmentPanelAction::ConfirmDeleteKey { .. } => {
                                Label::new(detail)
                                    .text_sm()
                                    .text_color(cx.theme().foreground)
                                    .into_any_element()
                            }
                        })
                        .child(
                            h_flex()
                                .gap_2()
                                .justify_end()
                                .child(
                                    Button::new("environment-action-cancel").with_size(FORM_CONTROL_SIZE)
                                        .ghost()
                                        .label(tr("Cancel"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.cancel_environment_panel_action(cx);
                                        })),
                                )
                                .child(
                                    Button::new("environment-action-confirm").with_size(FORM_CONTROL_SIZE)
                                        .with_variant(primary_variant)
                                        .label(primary_label)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.confirm_environment_panel_action(cx);
                                        })),
                                ),
                        ),
                ),
            )
            .into_any_element()
    }

    pub(super) fn start_create_environment(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.right_panel.environment_panel_action = Some(EnvironmentPanelAction::CreateEnvironment);
        self.right_panel
            .environment_panel_action_input
            .update(cx, |state, cx| {
                state.set_value("New Environment", window, cx);
                state.focus(window, cx);
            });
        cx.notify();
    }

    fn start_rename_environment(
        &mut self,
        environment_id: String,
        current_name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.right_panel.environment_panel_action = Some(EnvironmentPanelAction::RenameEnvironment {
            environment_id,
            current_name: current_name.clone(),
        });
        self.right_panel
            .environment_panel_action_input
            .update(cx, |state, cx| {
                state.set_value(current_name, window, cx);
                state.focus(window, cx);
            });
        cx.notify();
    }

    fn start_delete_environment(
        &mut self,
        environment_id: String,
        current_name: String,
        cx: &mut Context<Self>,
    ) {
        self.right_panel.environment_panel_action = Some(
            EnvironmentPanelAction::ConfirmDeleteEnvironment {
                environment_id,
                current_name,
            },
        );
        cx.notify();
    }

    fn start_rename_environment_key(
        &mut self,
        key_id: String,
        current_key: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.right_panel.environment_panel_action = Some(EnvironmentPanelAction::RenameKey {
            key_id,
            current_key: current_key.clone(),
        });
        self.right_panel
            .environment_panel_action_input
            .update(cx, |state, cx| {
                state.set_value(current_key, window, cx);
                state.focus(window, cx);
            });
        cx.notify();
    }

    fn start_set_environment_value(
        &mut self,
        key_id: String,
        current_key: String,
        current_value: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.right_panel.environment_panel_action = Some(EnvironmentPanelAction::SetValue {
            key_id,
            current_key,
            current_value: current_value.clone(),
        });
        self.right_panel
            .environment_panel_action_input
            .update(cx, |state, cx| {
                state.set_value(current_value, window, cx);
                state.focus(window, cx);
            });
        cx.notify();
    }

    fn start_delete_environment_key(
        &mut self,
        key_id: String,
        current_key: String,
        cx: &mut Context<Self>,
    ) {
        self.right_panel.environment_panel_action = Some(EnvironmentPanelAction::ConfirmDeleteKey {
            key_id,
            current_key,
        });
        cx.notify();
    }

    fn cancel_environment_panel_action(&mut self, cx: &mut Context<Self>) {
        self.right_panel.environment_panel_action = None;
        self.restore_workspace_focus(cx);
        cx.notify();
    }

    fn confirm_environment_panel_action(&mut self, cx: &mut Context<Self>) {
        let Some(action) = self.right_panel.environment_panel_action.clone() else {
            return;
        };

        let queued = match action {
            EnvironmentPanelAction::CreateEnvironment => {
                let name = self
                    .right_panel
                    .environment_panel_action_input
                    .read(cx)
                    .value()
                    .to_string();
                self.queue_gui_intent(GuiIntent::CreateEnvironment { name }, cx)
            }
            EnvironmentPanelAction::RenameEnvironment { environment_id, .. } => {
                let name = self
                    .right_panel
                    .environment_panel_action_input
                    .read(cx)
                    .value()
                    .to_string();
                self.queue_gui_intent(
                    GuiIntent::RenameEnvironment {
                        environment_id,
                        name,
                    },
                    cx,
                )
            }
            EnvironmentPanelAction::ConfirmDeleteEnvironment { environment_id, .. } => {
                self.queue_gui_intent(GuiIntent::DeleteEnvironment { environment_id }, cx)
            }
            EnvironmentPanelAction::RenameKey { key_id, .. } => {
                let key = self
                    .right_panel
                    .environment_panel_action_input
                    .read(cx)
                    .value()
                    .to_string();
                self.queue_gui_intent(GuiIntent::RenameEnvironmentKey { key_id, key }, cx)
            }
            EnvironmentPanelAction::SetValue { key_id, .. } => {
                let value = self
                    .right_panel
                    .environment_panel_action_input
                    .read(cx)
                    .value()
                    .to_string();
                self.queue_gui_intent(GuiIntent::SetEnvironmentValue { key_id, value }, cx)
            }
            EnvironmentPanelAction::ConfirmDeleteKey { key_id, .. } => {
                self.queue_gui_intent(GuiIntent::DeleteEnvironmentKey { key_id }, cx)
            }
        };

        if queued {
            self.right_panel.environment_panel_action = None;
            self.restore_workspace_focus(cx);
            cx.notify();
        }
    }

    pub(super) fn render_history_group_items(
        &self,
        cx: &Context<Self>,
        label: &str,
        items: &[ViewHistoryItem],
    ) -> impl IntoElement {
        v_flex()
            .child(
                div()
                    .pb_2()
                    .child(
                        h_flex()
                            .items_center()
                            .gap_2()
                            .child(Icon::new(IconName::ChevronDown).size(px(12.)))
                            .child(
                                Label::new(label.to_string())
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                            ),
                    ),
            )
            .children(items.iter().map(|item| {
                let color = self.method_color_for(&item.method, cx);
                self.render_history_item(cx, item, color)
                    .into_any_element()
            }))
    }
}

fn history_metadata_label(status: Option<&str>, duration: Option<&str>) -> String {
    match (status.filter(|value| !value.is_empty()), duration.filter(|value| !value.is_empty())) {
        (Some(status), Some(duration)) => format!("{status} · {duration}"),
        (Some(status), None) => status.to_string(),
        (None, Some(duration)) => duration.to_string(),
        (None, None) => String::new(),
    }
}

fn filter_collection_nodes(
    nodes: &[ViewCollectionNode],
    query: &str,
) -> Vec<ViewCollectionNode> {
    if query.is_empty() {
        return nodes.to_vec();
    }
    nodes
        .iter()
        .filter_map(|node| match node {
            ViewCollectionNode::Request { name, method, .. } => {
                (name.to_ascii_lowercase().contains(query)
                    || method.to_ascii_lowercase().contains(query))
                .then(|| node.clone())
            }
            ViewCollectionNode::Folder { id, name, children } => {
                if name.to_ascii_lowercase().contains(query) {
                    Some(node.clone())
                } else {
                    let children = filter_collection_nodes(children, query);
                    (!children.is_empty()).then(|| ViewCollectionNode::Folder {
                        id: id.clone(),
                        name: name.clone(),
                        children,
                    })
                }
            }
        })
        .collect()
}

fn compact_history_url(url: &str, max_chars: usize) -> String {
    let character_count = url.chars().count();
    if character_count <= max_chars {
        return url.to_string();
    }
    if max_chars <= 3 {
        return ".".repeat(max_chars);
    }

    let mut compact = url.chars().take(max_chars - 3).collect::<String>();
    compact.push_str("...");
    compact
}

fn history_no_matches_message(query: &str, starred_only: bool) -> &'static str {
    if !query.is_empty() {
        tr("No history entries match this search")
    } else if starred_only {
        tr("No starred history entries")
    } else {
        tr("No history entries match the current filters")
    }
}

fn environment_matches_query(environment: &ViewEnvironment, query: &str) -> bool {
    query.is_empty()
        || environment.name.to_ascii_lowercase().contains(query)
        || environment
            .values
            .iter()
            .any(|value| environment_value_matches_query(value, query))
}

fn environment_value_matches_query(value: &ViewEnvironmentValue, query: &str) -> bool {
    value.key.to_ascii_lowercase().contains(query)
        || value.value.to_ascii_lowercase().contains(query)
}
