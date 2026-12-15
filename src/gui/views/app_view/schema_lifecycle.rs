//! Presentation-only schema provenance. No endpoints or credential values are retained.
use super::tr;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Provenance {
    #[default]
    Empty,
    Local,
    Current,
    Stale,
    Failed,
    Canceled,
}

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct SchemaLifecycle {
    revision: u64,
    loading: Option<u64>,
    provenance: Provenance,
}

impl SchemaLifecycle {
    pub(super) fn cached() -> Self {
        Self {
            provenance: Provenance::Stale,
            ..Self::default()
        }
    }

    pub(super) fn local() -> Self {
        Self {
            provenance: Provenance::Local,
            ..Self::default()
        }
    }

    pub(super) fn invalidate(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        if self.provenance == Provenance::Current {
            self.provenance = Provenance::Stale;
        }
    }

    pub(super) fn begin(&mut self) {
        self.loading = Some(self.revision);
    }

    pub(super) fn loaded(&mut self) {
        self.provenance = if self.loading.take() == Some(self.revision) {
            Provenance::Current
        } else {
            Provenance::Stale
        };
    }

    pub(super) fn failed(&mut self) {
        self.loading = None;
        self.provenance = Provenance::Failed;
    }

    pub(super) fn cancel(&mut self) {
        if self.loading.take().is_some() {
            self.provenance = Provenance::Canceled;
        }
        self.invalidate();
    }

    pub(super) fn is_loading(&self) -> bool {
        self.loading.is_some()
    }

    pub(super) fn badge(&self) -> &'static str {
        if self.is_loading() {
            return tr("Schema refreshing");
        }
        tr(match self.provenance {
            Provenance::Current => "Schema current",
            Provenance::Local => "Schema local",
            _ => "Schema unverified",
        })
    }

    pub(super) fn label(&self) -> &'static str {
        if self.is_loading() {
            return tr("Refreshing schema; previous content is unverified");
        }
        tr(match self.provenance {
            Provenance::Empty => "No schema loaded",
            Provenance::Local => "Local descriptors; usable offline, not verified against endpoint",
            Provenance::Current => "Schema loaded for current inputs",
            Provenance::Stale => "Inputs or connection changed; refresh to verify schema",
            Provenance::Failed => "Schema refresh failed; retained content is unverified",
            Provenance::Canceled => "Schema refresh canceled; retained content is unverified",
        })
    }
}

impl super::RustmanAppView {
    pub(super) fn invalidate_schema_security(
        &mut self,
        next: &crate::gui::snapshot::GuiSnapshot,
        cx: &mut gpui_kit::Context<Self>,
    ) {
        let global_changed = self.snapshot.tls_profiles != next.tls_profiles
            || self.snapshot.network != next.network
            || self.snapshot.available_credentials != next.available_credentials
            || self.snapshot.oauth_statuses != next.oauth_statuses;
        let request_changed = |id: Option<&String>| {
            let old = id.and_then(|id| self.snapshot.sidebar.requests.iter().find(|r| &r.id == id));
            let new = id.and_then(|id| next.sidebar.requests.iter().find(|r| &r.id == id));
            match (old, new) {
                (Some(old), Some(new)) => {
                    old.definition.variables != new.definition.variables
                        || old.definition.protocol.http_security()
                            != new.definition.protocol.http_security()
                }
                _ => false,
            }
        };
        let graphql_changed = global_changed
            || request_changed(
                self.graphql
                    .drafts
                    .get(self.graphql.active_draft_index)
                    .and_then(|d| d.request_id.as_ref()),
            );
        let grpc_changed = global_changed || request_changed(self.grpc.read(cx).request_id());
        if graphql_changed {
            self.graphql.schema_lifecycle.invalidate();
        }
        if grpc_changed {
            self.grpc.update(cx, |view, _| view.invalidate_schema());
        }
    }
}
