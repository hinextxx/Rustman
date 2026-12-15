//! Destination choice only; application policy validates and commits the move.
use super::*;
use gpui_kit::component::{dialog::DialogButtonProps, select::Select};
use rustman_application::domain::{CollectionId, RequestId, catalog::Member};

impl RustmanAppView {
    pub(super) fn open_move_saved_item(
        &mut self,
        id: &str,
        collection: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let sidebar = &self.snapshot.sidebar;
        let source = if collection {
            sidebar
                .collections
                .iter()
                .find(|c| c.id == id)
                .map(|c| (c.name.clone(), c.parent_id.clone()))
        } else {
            sidebar
                .root_requests
                .iter()
                .find(|r| r.id == id)
                .map(|r| (r.name.clone(), None))
                .or_else(|| {
                    sidebar.collections.iter().find_map(|c| {
                        c.requests
                            .iter()
                            .find(|r| r.id == id)
                            .map(|r| (r.name.clone(), Some(c.id.clone())))
                    })
                })
        };
        let Some((name, expected_parent)) = source else {
            self.set_local_error_message("Saved item no longer exists", cx);
            return;
        };
        let item = if collection {
            serde_json::from_value::<CollectionId>(serde_json::Value::String(id.into()))
                .map(|id| Member::Collection { id })
        } else {
            serde_json::from_value::<RequestId>(serde_json::Value::String(id.into()))
                .map(|id| Member::Request { id })
        };
        let Ok(item) = item else {
            self.set_local_error_message("Invalid saved item identity", cx);
            return;
        };
        let mut choices = Vec::new();
        for candidate in &sidebar.collections {
            let mut cursor = Some(candidate.id.as_str());
            let mut visited = HashSet::new();
            let mut allowed = true;
            while let Some(current) = cursor {
                if !visited.insert(current) || (collection && current == id) {
                    allowed = false;
                    break;
                }
                let Some(parent) = sidebar.collections.iter().find(|c| c.id == current) else {
                    allowed = false;
                    break;
                };
                cursor = parent.parent_id.as_deref();
            }
            if allowed {
                choices.push((
                    format!(
                        "{} [{}]",
                        catalog_navigation::collection_path(&sidebar.collections, &candidate.id),
                        candidate.id
                    ),
                    Some(candidate.id.clone()),
                ));
            }
        }
        choices.sort_by(|a, b| a.0.cmp(&b.0));
        choices.insert(0, ("Unfiled / workspace root".into(), None));
        let selected = choices
            .iter()
            .position(|(_, parent)| *parent == expected_parent)
            .unwrap_or(0);
        let select = cx.new(|cx| {
            SelectState::new(
                SearchableVec::new(
                    choices
                        .iter()
                        .map(|(label, _)| label.clone())
                        .collect::<Vec<String>>(),
                ),
                Some(IndexPath::default().row(selected)),
                window,
                cx,
            )
            .searchable(true)
        });
        let workspace = self.workspaces.identity();
        let view = cx.entity();
        self.open_deferred_confirmation(cx, move |dialog, window, _| {
            let view = view.clone();
            let choices = choices.clone();
            let select_action = select.clone();
            let item = item.clone();
            let expected_parent = expected_parent.clone();
            let workspace = workspace.clone();
            dialog.w(px(680.).min(window.viewport_size().width - px(48.)))
                .title(format!("Move {name}"))
                .child("Move the saved item and its existing children. Request drafts stay unchanged. No request is sent or saved.")
                .child("HTTP inheritance follows the destination ancestry. Requests in Override mode are unchanged. Inspect Collection defaults before sending; a mismatched origin is rejected, not forwarded.")
                .child(Select::new(&select).w_full().placeholder(tr("Choose destination")))
                .confirm().button_props(DialogButtonProps::default().show_cancel(true).ok_text(tr("Review move")))
                .on_ok(move |_, _, cx| {
                    let destination = select_action.read(cx).selected_value()
                        .and_then(|label| choices.iter().find(|(candidate, _)| candidate == label))
                        .map(|(_, parent)| parent.clone());
                    let Some(destination) = destination else { return false; };
                    view.update(cx, |this, cx| {
                        if this.workspaces.identity() != workspace || this.workspaces.frozen {
                            this.set_local_error_message("Workspace changed; reopen Move to", cx);
                            return false;
                        }
                        let Some(workspace) = workspace.clone() else { return false; };
                        let parse = |value: &Option<String>| value.as_deref().map(str::parse::<CollectionId>).transpose();
                        let (Ok(expected_parent), Ok(destination)) = (parse(&expected_parent), parse(&destination)) else { return false; };
                        let operation = uuid::Uuid::new_v4();
                        if this.queue_gui_intent(GuiIntent::PreviewSavedItemMove { operation, movement: crate::gui::intent::SavedItemMove {
                            workspace: workspace.0, item: item.clone(), expected_parent, destination,
                        } }, cx) {
                            this.move_review = Some((operation, workspace));
                            true
                        } else { false }
                    })
                })
        });
    }

    pub(super) fn apply_saved_item_move_preview(
        &mut self,
        operation: uuid::Uuid,
        movement: crate::gui::intent::SavedItemMove,
        result: Result<rustman_application::http_defaults::HttpDefaultsMovePreview, String>,
        cx: &mut Context<Self>,
    ) {
        let Some((expected, workspace)) = self.move_review.clone() else {
            return;
        };
        if expected != operation
            || self.workspaces.identity().as_ref() != Some(&workspace)
            || self.workspaces.frozen
            || self.shutdown_pending
        {
            return;
        }
        self.move_review = None;
        let preview = match result {
            Ok(preview) => preview,
            Err(error) => {
                self.set_local_error_message(error, cx);
                return;
            }
        };
        let destination = movement
            .destination
            .map(|id| {
                catalog_navigation::collection_path(
                    &self.snapshot.sidebar.collections,
                    &id.to_string(),
                )
            })
            .unwrap_or_else(|| "Unfiled / workspace root".into());
        let owner = cx.entity();
        self.open_deferred_confirmation(cx, move |dialog, window, _| {
            let layout = ui_layout::DialogLayout::new(window.viewport_size(), px(800.));
            let mut body = layout.content().gap_2().child(format!("Destination: {destination}"))
                .child(format!("{} HTTP requests in the moved scope. Showing at most 32; values and credentials are hidden.", preview.affected_http_requests))
                .child("Pre-script saved-state preview only; unsaved edits and script changes are not evaluated. Final origin scope is checked on Send. No request, script or service is executed by Move.");
            for description in &preview.descriptions { body = body.child(gpui_kit::component::label::Label::new(description.clone()).text_sm().whitespace_normal()); }
            let owner = owner.clone(); let movement = movement.clone(); let workspace = workspace.clone(); let revision = preview.workspace_revision;
            layout.frame(dialog).title(tr("Review saved item move"))
                .child(layout.scrolling_form(px((160. + preview.descriptions.len() as f32 * 64.).min(400.))).child(body))
                .confirm().button_props(DialogButtonProps::default().show_cancel(true).ok_text(tr("Confirm move")))
                .on_ok(move |_, _, cx| owner.update(cx, |this, cx| {
                    if this.workspaces.identity().as_ref() != Some(&workspace) || this.workspaces.frozen { this.set_local_error_message("Workspace changed; reopen Move to", cx); return false; }
                    this.queue_gui_intent(GuiIntent::MoveSavedItemReviewed { movement: movement.clone(), revision }, cx)
                }))
        });
    }
}
