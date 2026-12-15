//! Session-only server acknowledgements; never infer revised settings from requested values.
use super::*;

pub(super) struct GroupAcknowledgement {
    subscription_id: Option<u64>,
    revised_publishing_ms: Option<u64>,
}

impl GroupAcknowledgement {
    pub(super) fn from_response(row: &BTreeMap<String, DataValue>) -> Self {
        let unsigned = |key: &str| match row.get(key) {
            Some(DataValue::Unsigned(value)) => Some(*value),
            _ => None,
        };
        Self {
            subscription_id: unsigned("subscription_id"),
            revised_publishing_ms: unsigned("revised_publishing_ms"),
        }
    }
}

impl OpcUaMonitorView {
    pub(super) fn selected_group_scope(&self) -> String {
        let Some(draft) = self.current() else {
            return "No group selected".into();
        };
        let enabled = draft
            .config
            .nodes
            .iter()
            .filter(|node| !draft.disabled.contains(*node))
            .count();
        let fresh = draft
            .config
            .nodes
            .iter()
            .filter(|node| {
                !draft.disabled.contains(*node)
                    && self
                        .fresh
                        .contains(&(draft.config.name.clone(), (*node).clone()))
            })
            .count();
        let state = self.acknowledged.get(&draft.config.name).map_or_else(
            || "No current-session server acknowledgement".into(),
            |ack| {
                format!(
                    "Subscription {} / requested publish {} ms / server publish {} ms",
                    ack.subscription_id
                        .map_or_else(|| "unavailable".into(), |value| value.to_string()),
                    draft.config.publishing_ms,
                    ack.revised_publishing_ms
                        .map_or_else(|| "unavailable".into(), |value| value.to_string())
                )
            },
        );
        format!(
            "{} acknowledged groups / {}. {state}. {fresh}/{enabled} enabled nodes have fresh received samples; inspect per-node quality. Latest values only, not lossless history.",
            self.acknowledged.len(),
            rustman_iot_api::MAX_MONITOR_GROUPS
        )
    }
}
