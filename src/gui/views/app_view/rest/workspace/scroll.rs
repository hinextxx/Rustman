use crate::gui::views::app_view::state::KeyValueKind;
use gpui_kit::ScrollHandle;
use std::{cell::RefCell, collections::HashMap};

#[derive(Default)]
pub(in crate::gui::views::app_view) struct RequestScrollState(
    RefCell<HashMap<(String, usize), ScrollHandle>>,
);

impl RequestScrollState {
    pub(in crate::gui::views::app_view) fn handle(
        &self,
        request_id: &str,
        kind: KeyValueKind,
    ) -> ScrollHandle {
        self.0
            .borrow_mut()
            .entry((request_id.to_string(), kind as usize))
            .or_default()
            .clone()
    }

    pub(in crate::gui::views::app_view) fn retain_requests(&self, is_open: impl Fn(&str) -> bool) {
        self.0.borrow_mut().retain(|(id, _), _| is_open(id));
    }
}
