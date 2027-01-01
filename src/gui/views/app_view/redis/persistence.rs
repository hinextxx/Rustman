//! Native request/recovery integration; reopening never resumes a connection.
use super::*;

const UNTITLED: &str = "Untitled Redis Request";

impl RedisWorkspace {
    pub(in crate::gui::views::app_view) fn request_id(&self) -> Option<&String> {
        self.id.as_ref()
    }
    pub(in crate::gui::views::app_view) fn prefer(&mut self, id: Option<String>) {
        self.preferred = id;
    }
    pub(in crate::gui::views::app_view) fn expect_selection(&mut self) {
        self.observed_selection = None;
    }
    pub(in crate::gui::views::app_view) fn busy(&self) -> bool {
        self.saving || self.creating || self.cancellation.is_some() || self.pubsub.busy() || self.write.busy()
    }

    pub(in crate::gui::views::app_view) fn dirty(&self, cx: &App) -> bool {
        if self.pending.is_some() {
            return false;
        }
        let current = self.capture_fields(cx);
        match &self.baseline {
            Some((name, saved)) => {
                current != *saved || self.name.read(cx).value().as_ref() != name
            }
            None => {
                current != RedisDefinition::default()
                    || self.name.read(cx).value().as_ref() != UNTITLED
            }
        }
    }

    pub(in crate::gui::views::app_view) fn rename(
        &mut self,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        self.name
            .update(cx, |state, cx| state.set_value(name, window, cx));
        self.flush(cx)
    }

    pub(in crate::gui::views::app_view) fn capture(
        &self,
        cx: &App,
    ) -> Result<RedisDefinition, String> {
        let draft = self.capture_fields(cx);
        draft.validate_for_save().map_err(tr)?;
        Ok(draft)
    }

    // Compare even unloaded legacy endpoints without making them serializable.
    fn capture_fields(&self, cx: &App) -> RedisDefinition {
        RedisDefinition {
            security: self.security.clone(),
            write: self.write.capture(cx),
            pubsub: self.pubsub.capture_subscription(cx),
            publication: self.pubsub.capture_publication(cx),
            endpoint: self.url.read(cx).value().to_string(),
            timeout_ms: self.timeout.read(cx).value().to_string(),
            operation: self.operation,
            key: self.key.read(cx).value().to_string(),
            key_encoding: self.key_encoding,
            pattern: self.pattern.read(cx).value().to_string(),
            pattern_encoding: self.pattern_encoding,
            scan_count: self.count.read(cx).value().to_string(),
        }
    }

    pub(in crate::gui::views::app_view) fn flush(
        &mut self,
        cx: &Context<Self>,
    ) -> Result<(), String> {
        if self.pending.is_some()
            || self.saving
            || self.creating
            || ((self.id.is_none() || self.baseline.as_ref().is_some_and(|(_, draft)| draft.endpoint_unavailable()))
                && !self.dirty(cx))
        {
            return Ok(());
        }
        let operation = uuid::Uuid::new_v4();
        let name = self.name.read(cx).value().to_string();
        let draft = self.capture(cx)?;
        self.tx
            .send(GuiIntent::SaveRedisRequest {
                operation,
                request_id: self.id.clone(),
                name: name.clone(),
                draft: Box::new(draft.clone()),
            })
            .map_err(|error| error.message().to_string())?;
        if self.id.is_none() {
            self.creating = true;
        }
        self.draft_pending = Some((operation, false, name, draft));
        Ok(())
    }

    pub(in crate::gui::views::app_view) fn save(&mut self, cx: &mut Context<Self>) {
        if self.saving || self.creating || self.pending.is_some() {
            return;
        }
        let draft = match self.capture(cx) {
            Ok(draft) => draft,
            Err(error) => {
                self.status = error;
                cx.notify();
                return;
            }
        };
        let operation = uuid::Uuid::new_v4();
        let name = self.name.read(cx).value().to_string();
        match self.tx.send(GuiIntent::CommitStandaloneRequest {
            operation,
            request_id: self.id.clone(),
            definition: Box::new(RequestDefinition::new(
                name.clone(),
                ProtocolDefinition::Redis(draft.clone()),
            )),
        }) {
            Ok(()) => {
                self.save_pending = Some((operation, name, draft));
                self.saving = true;
                self.status = "Saving request...".into();
            }
            Err(error) => self.status = error.message().into(),
        }
        cx.notify();
    }

    pub(in crate::gui::views::app_view) fn finish_save(
        &mut self,
        operation: uuid::Uuid,
        id: Option<String>,
        error: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if self.save_pending.as_ref().map(|pending| pending.0) != Some(operation) {
            return;
        }
        let (_, name, draft) = self.save_pending.take().expect("matching save operation");
        if let Some(id) = id {
            self.observed_selection = Some(id.clone());
            self.preferred = Some(id.clone());
            self.id = Some(id);
        }
        self.saving = false;
        self.status = if let Some(error) = error {
            error
        } else {
            self.baseline = Some((name, draft));
            "Saved Redis definition - live connections are never saved".into()
        };
        cx.notify();
    }

    pub(in crate::gui::views::app_view) fn new_request(
        &mut self,
        name: String,
        cx: &mut Context<Self>,
    ) {
        if self.busy() {
            return;
        }
        if let Err(error) = self.flush(cx) {
            self.status = error;
            cx.notify();
            return;
        }
        let operation = uuid::Uuid::new_v4();
        match self.tx.send(GuiIntent::SaveRedisRequest {
            operation,
            request_id: None,
            name: name.clone(),
            draft: Box::default(),
        }) {
            Ok(()) => {
                self.draft_pending = Some((operation, true, name, RedisDefinition::default()));
                self.creating = true;
                self.status = "Creating Redis draft...".into();
            }
            Err(error) => self.status = error.message().into(),
        }
        cx.notify();
    }

    pub(in crate::gui::views::app_view) fn finish_draft(
        &mut self,
        operation: uuid::Uuid,
        id: Option<String>,
        error: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if self.draft_pending.as_ref().map(|pending| pending.0) != Some(operation) {
            return;
        }
        let (_, reset, name, draft) = self.draft_pending.take().expect("matching draft update");
        self.creating = false;
        if let Some(error) = error {
            self.status = error;
        } else if let Some(id) = id {
            self.id = Some(id.clone());
            self.preferred = Some(id.clone());
            self.observed_selection = Some(id);
            if reset {
                self.baseline = Some((name, draft));
                self.pending = self.baseline.clone();
                self.response = None;

                self.status = "New Redis draft - use Save to commit".into();
            }
        }
        cx.notify();
    }

    pub(in crate::gui::views::app_view) fn sync(
        &mut self,
        snapshot: &GuiSnapshot,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.saving || self.draft_pending.is_some() {
            return false;
        }
        let selection_changed = self.observed_selection != snapshot.sidebar.selected_request_id;
        self.observed_selection = snapshot.sidebar.selected_request_id.clone();
        if snapshot.status.last_error.is_some() {
            self.creating = false;
        }
        let selected = realtime::request_tabs::editor_request(
            snapshot,
            RealtimeMode::Redis,
            self.id.as_ref().or(self.preferred.as_ref()),
            selection_changed,
        );
        if self.creating && selected.is_some_and(|row| Some(&row.id) == self.id.as_ref()) {
            return false;
        }
        if let Some(request) = selected {
            if let ProtocolDefinition::Redis(draft) = &request.definition.protocol {
                if self.id.as_ref() != Some(&request.id)
                    || (selection_changed
                        && snapshot.sidebar.selected_request_id.as_ref() == Some(&request.id)
                        && !self.busy())
                {
                    if self.cancellation.is_some() || self.pubsub.busy() || self.write.busy() {
                        self.disconnect(cx);
                        return false;
                    }
                    self.id = Some(request.id.clone());
                    self.preferred = self.id.clone();
                    self.baseline = Some((request.name.clone(), draft.clone()));
                    self.pending = self.baseline.clone();
                    self.creating = false;
                    self.response = None;

                    self.status = if draft.endpoint_unavailable() {
                        tr("Replace the unavailable Redis endpoint before saving or connecting").into()
                    } else {
                        "Disconnected - no read or cursor is restored".into()
                    };
                    cx.notify();
                    return snapshot.sidebar.selected_request_id.as_ref() == Some(&request.id);
                }
            }
        }
        if self
            .id
            .as_ref()
            .is_some_and(|id| !snapshot.sidebar.requests.iter().any(|row| &row.id == id))
        {
            self.disconnect(cx);
            if self.cancellation.is_some() || self.pubsub.busy() || self.write.busy() {
                return false;
            }
            self.id = None;
            self.preferred = None;
            self.baseline = None;
            self.pending = Some((UNTITLED.into(), RedisDefinition::default()));
            self.response = None;

            cx.notify();
        }
        false
    }
}
