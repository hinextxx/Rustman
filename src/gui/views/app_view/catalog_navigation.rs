use super::view_state::ViewCollectionNode;
use super::*;
use rustman_application::domain::catalog::Member;

pub(super) fn collection_path(
    collections: &[crate::gui::snapshot::CollectionItem],
    id: &str,
) -> String {
    let mut names = Vec::new();
    let mut cursor = Some(id);
    let mut visited = HashSet::new();
    while let Some(id) = cursor {
        if !visited.insert(id)
            || visited.len() > rustman_application::domain::catalog::MAX_COLLECTION_DEPTH
        {
            return "Unavailable collection path".into();
        }
        let Some(collection) = collections.iter().find(|c| c.id == id) else {
            return "Unavailable collection path".into();
        };
        names.push(collection.name.as_str());
        cursor = collection.parent_id.as_deref();
    }
    names.reverse();
    names.join(" / ")
}

pub(super) fn visible_collection_rows<'a>(
    nodes: &'a [ViewCollectionNode],
    collapsed: &HashSet<String>,
    searching: bool,
) -> Vec<(&'a ViewCollectionNode, usize)> {
    let mut rows = Vec::new();
    let mut stack = nodes.iter().rev().map(|node| (node, 0)).collect::<Vec<_>>();
    while let Some((node, depth)) = stack.pop() {
        rows.push((node, depth));
        if let ViewCollectionNode::Folder { id, children, .. } = node {
            if searching || !collapsed.contains(id) {
                stack.extend(children.iter().rev().map(|child| (child, depth + 1)));
            }
        }
    }
    rows
}

impl RustmanAppView {
    pub(super) fn reveal_catalog_item(&mut self, item: Member, cx: &mut Context<Self>) {
        self.catalog_reveal = Some(item);
        cx.notify();
    }

    pub(super) fn apply_catalog_reveal(&mut self, cx: &mut Context<Self>) {
        let Some(item) = self.catalog_reveal.take() else {
            return;
        };
        let id = match item {
            Member::Collection { id } => id.to_string(),
            Member::Request { id } => id.to_string(),
        };
        let mut cursor = match item {
            Member::Collection { .. } => Some(id.clone()),
            Member::Request { .. } => self
                .snapshot
                .sidebar
                .collections
                .iter()
                .find(|c| c.requests.iter().any(|r| r.id == id))
                .map(|c| c.id.clone()),
        };
        let mut visited = HashSet::new();
        while let Some(parent) = cursor {
            if !visited.insert(parent.clone()) {
                break;
            }
            self.right_panel.collapsed_collection_ids.remove(&parent);
            cursor = self
                .snapshot
                .sidebar
                .collections
                .iter()
                .find(|c| c.id == parent)
                .and_then(|c| c.parent_id.clone());
        }
        self.right_panel.tab = RightSidebarTab::Collections;
        let rows = visible_collection_rows(
            &self.view.collections,
            &self.right_panel.collapsed_collection_ids,
            false,
        );
        let index = rows.iter().position(|(node, _)| match node {
            ViewCollectionNode::Folder { id: candidate, .. }
            | ViewCollectionNode::Request { id: candidate, .. } => *candidate == id,
        });
        let search = self.right_panel.collections_search_input.clone();
        let scroll = self.right_panel.collections_scroll.clone();
        command_admission::defer_window_operation(self.window_handle, cx, move |window, cx| {
            search.update(cx, |state, cx| state.set_value("", window, cx));
            if let Some(index) = index {
                scroll.scroll_to_item(index);
            }
        });
        cx.notify();
    }
}
