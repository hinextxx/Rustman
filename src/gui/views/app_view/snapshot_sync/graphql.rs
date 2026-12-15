use super::*;

impl RustmanAppView {
    pub(super) fn sync_native_graphql_drafts(&mut self, first_snapshot: bool, cx: &mut Context<Self>) -> bool {
        let native_drafts = self
            .view
            .requests
            .iter()
            .filter_map(|request| graphql_draft_from_definition(&request.id, &request.definition))
            .collect::<Vec<_>>();
        if self.snapshot.status.last_error.is_some() {
            self.graphql.native_request_creation_pending = false;
            self.graphql.native_request_save_pending = false;
        }
        if native_drafts.is_empty() {
            let changed = remove_stale_graphql_drafts(
                &mut self.graphql.drafts,
                &mut self.graphql.draft_runtime,
                &mut self.graphql.active_draft_index,
            );
            if changed {
                self.disconnect_graphql_for_draft_change();
                self.schedule_gui_session_save(cx);
            }
            return changed;
        }

        let active_draft = self.current_graphql_draft(cx);
        let active_runtime = self
            .graphql
            .draft_runtime
            .get(self.graphql.active_draft_index)
            .cloned()
            .unwrap_or_default();
        let previous_active_id = active_draft.request_id.clone();
        let selected_id = self.snapshot.sidebar.selected_request_id.as_deref();
        let previous_request_ids = self
            .graphql
            .drafts
            .iter()
            .filter_map(|draft| draft.request_id.clone())
            .collect::<Vec<_>>();
        let binds_new_request = graphql_binds_created_request(
            active_draft.request_id.as_deref(),
            selected_id,
            &previous_request_ids,
        ) && selected_id.is_some_and(|selected| {
            native_drafts
                .iter()
                .any(|(draft, _, _)| draft.request_id.as_deref() == Some(selected))
        });

        // Older in-flight snapshots must not replace edits waiting for their new ID.
        if self.graphql.native_request_creation_pending && !binds_new_request {
            return false;
        }

        let previous_drafts = std::mem::take(&mut self.graphql.drafts);
        let previous_runtime = std::mem::take(&mut self.graphql.draft_runtime);
        let mut drafts = Vec::with_capacity(native_drafts.len());
        let mut runtimes = Vec::with_capacity(native_drafts.len());
        for (mut draft, password, token) in native_drafts {
            let request_id = draft.request_id.clone().unwrap_or_default();
            if binds_new_request && selected_id == Some(request_id.as_str()) {
                draft = active_draft.clone();
                draft.request_id = Some(request_id.clone());
                runtimes.push(active_runtime.clone());
            } else {
                let mut runtime = previous_drafts
                    .iter()
                    .position(|previous| {
                        previous.request_id.as_deref() == Some(request_id.as_str())
                    })
                    .and_then(|index| previous_runtime.get(index).cloned())
                    .unwrap_or_default();
                runtime.auth_password = password;
                runtime.auth_token = token;
                runtimes.push(runtime);
            }
            drafts.push(draft);
        }

        let active_index = selected_id
            .and_then(|selected| {
                drafts
                    .iter()
                    .position(|draft| draft.request_id.as_deref() == Some(selected))
            })
            .or_else(|| {
                previous_active_id.as_deref().and_then(|previous| {
                    drafts
                        .iter()
                        .position(|draft| draft.request_id.as_deref() == Some(previous))
                })
            })
            .unwrap_or(0);
        let next_active_id = drafts[active_index].request_id.clone();
        if previous_active_id != next_active_id && previous_active_id.is_some() {
            self.disconnect_graphql_for_draft_change();
        }
        self.graphql.drafts = drafts;
        self.graphql.draft_runtime = runtimes;
        self.graphql.active_draft_index = active_index;
        let request_ids = self
            .graphql
            .drafts
            .iter()
            .filter_map(|draft| draft.request_id.clone())
            .collect::<Vec<_>>();
        if previous_request_ids != request_ids {
            self.schedule_gui_session_save(cx);
        }
        if binds_new_request {
            self.graphql.native_request_creation_pending = false;
            self.queue_active_graphql_update(cx);
            if std::mem::take(&mut self.graphql.native_request_save_pending) {
                if let Some(request_id) = self.graphql.drafts[active_index].request_id.clone() {
                    self.queue_gui_intent(GuiIntent::SaveRequest { request_id }, cx);
                }
            }
        }
        graphql_editor_requires_snapshot_reload(
            first_snapshot,
            binds_new_request,
            previous_active_id.as_deref(),
            next_active_id.as_deref(),
        )
    }
}
