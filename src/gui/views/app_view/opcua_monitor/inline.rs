use super::super::point_cell::PointCellEditor;
use super::*;

const FINISH_CELL: &str =
    "Apply the NodeId cell with Enter/check or cancel with Escape before continuing.";
pub(super) const CELL_TOOLTIP: &str =
    "Edit definition in place; Enter applies, Escape cancels, Save persists";

pub(super) struct MonitorCellEdit {
    pub(super) revision: u64,
    pub(super) node: String,
    pub(super) editor: Entity<PointCellEditor>,
}

impl OpcUaMonitorView {
    pub(super) fn ensure_cell_finished(&self) -> Result<(), String> {
        if self.has_cell_edit() {
            Err(FINISH_CELL.into())
        } else {
            Ok(())
        }
    }

    pub(super) fn block_cell_action(&mut self, cx: &mut Context<Self>) -> bool {
        if let Err(message) = self.ensure_cell_finished() {
            self.message = message;
            cx.notify();
            true
        } else {
            false
        }
    }

    pub(super) fn node_edit_blocked(&self) -> bool {
        self.busy
            || self.recovering()
            || self.recovery_cancel_requested
            || self.browsing
            || self
                .current()
                .is_none_or(|draft| self.active.contains(&draft.config.name))
    }

    pub(super) fn edit_node_cell(
        &mut self,
        node: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.block_cell_action(cx) {
            return;
        }
        if self.node_edit_blocked()
            || self
                .current()
                .is_none_or(|draft| !draft.config.nodes.contains(&node))
        {
            self.message =
                "Finish pending operations and stop this group before editing its NodeIds.".into();
            cx.notify();
            return;
        }
        // Each editor invalidates older dialogs and callbacks, even after cancellation.
        self.scope_revision = self.scope_revision.wrapping_add(1);
        let scope = self.definition_scope(cx);
        let revision = self.scope_revision;
        let owner = cx.entity().downgrade();
        let cancel_owner = owner.clone();
        let original = node.clone();
        self.table.update(cx, |table, cx| {
            if let Some(row) = table
                .delegate()
                .rows
                .iter()
                .position(|row| row.node == node)
            {
                table.scroll_to_row(row, cx);
                table.scroll_to_col(2, cx);
            }
        });
        let editor = cx.new(|cx| {
            PointCellEditor::new(
                node.clone(),
                Vec::new(),
                "Apply to draft (Enter); Save explicitly to persist",
                move |value, window, cx| {
                    owner
                        .update(cx, |this, cx| {
                            let result =
                                this.commit_node_cell(&scope, &original, value, window, cx);
                            if let Err(error) = &result {
                                this.message = error.clone();
                                cx.notify();
                            }
                            result
                        })
                        .unwrap_or_else(|_| Err("Monitoring workspace closed".into()))
                },
                move |window, cx| {
                    let _ = cancel_owner.update(cx, |this, cx| {
                        if this
                            .cell_edit
                            .as_ref()
                            .is_some_and(|edit| edit.revision == revision)
                        {
                            this.finish_node_cell(window, cx);
                            this.message =
                                "NodeId edit canceled; the definition is unchanged.".into();
                        }
                    });
                },
                window,
                cx,
            )
        });
        self.cell_edit = Some(MonitorCellEdit {
            revision,
            node,
            editor,
        });
        self.message = "Edit NodeId: Enter/check applies to the draft; Escape cancels. Save persists. Observed values stay read-only; no network operation is sent.".into();
        self.refresh(cx);
    }

    fn commit_node_cell(
        &mut self,
        scope: &MonitorExchangeScope,
        original: &str,
        value: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if self
            .cell_edit
            .as_ref()
            .is_none_or(|edit| edit.revision != scope.revision || edit.node != original)
            || &self.definition_scope(cx) != scope
        {
            return Err(
                "Session, group or definitions changed; cancel and reopen the NodeId cell.".into(),
            );
        }
        if self.node_edit_blocked() {
            return Err(
                "Stop this group and finish pending operations before applying the NodeId.".into(),
            );
        }
        let replacement = value.trim();
        let key = node_id_key(replacement)?;
        let draft = self.current().ok_or("Monitoring group no longer exists")?;
        if draft
            .config
            .nodes
            .iter()
            .any(|node| node != original && node_id_key(node).is_ok_and(|other| other == key))
        {
            return Err("Duplicate node IDs are not allowed in one group".into());
        }
        let group = draft.config.name.clone();
        self.drafts = monitor_management::replace_node(
            &self.drafts,
            &group,
            original,
            replacement,
        )?;
        if self.selected_nodes.remove(original) {
            self.selected_nodes.insert(replacement.to_string());
        }
        if original != replacement {
            // Samples belong to the observed NodeId, never to its replacement definition.
            for node in [original, replacement] {
                let key = (group.clone(), node.to_string());
                self.samples.remove(&key);
                self.snapshots.remove(&key);
                self.fresh.remove(&key);
            }
            self.trend.clear();
        }
        self.finish_node_cell(window, cx);
        self.message =
            "NodeId applied to draft; Save to persist. No read, write or subscription was sent."
                .into();
        Ok(())
    }

    fn finish_node_cell(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.cell_edit = None;
        self.scope_revision = self.scope_revision.wrapping_add(1);
        self.refresh(cx);
        self.table.read(cx).focus_handle(cx).focus(window, cx);
    }
}

// Bounded local-form syntax only, not server existence or full OPC UA validation.
// Group/config validation remains in the application.
// UUID and opaque identifiers use existing library codecs, not a protocol implementation.
pub(super) fn node_id_key(value: &str) -> Result<String, String> {
    use base64::{engine::general_purpose::STANDARD, Engine as _};
    let value = value.trim();
    if value.is_empty() || value.len() > 512 {
        return Err("Node IDs must contain 1-512 bytes".into());
    }
    let invalid =
        || "Unsupported NodeId syntax. Use [ns=0;]i=123, s=Name, g=UUID or b=base64.".to_string();
    let (namespace, identifier) = if let Some(rest) = value.strip_prefix("ns=") {
        let (namespace, identifier) = rest.split_once(';').ok_or_else(invalid)?;
        if namespace.is_empty() || !namespace.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(invalid());
        }
        (namespace.parse::<u16>().map_err(|_| invalid())?, identifier)
    } else {
        (0, value)
    };
    let (kind, payload) = identifier.split_once('=').ok_or_else(invalid)?;
    if payload.is_empty() {
        return Err(invalid());
    }
    let payload = match kind {
        "i" if payload.bytes().all(|byte| byte.is_ascii_digit()) => {
            payload.parse::<u32>().map_err(|_| invalid())?.to_string()
        }
        // Leave string literal semantics to the upstream protocol adapter.
        "s" => payload.to_string(),
        "g" => uuid::Uuid::parse_str(payload)
            .map_err(|_| invalid())?
            .to_string(),
        "b" => STANDARD.encode(STANDARD.decode(payload).map_err(|_| invalid())?),
        _ => return Err(invalid()),
    };
    Ok(format!("ns={namespace};{kind}={payload}"))
}
