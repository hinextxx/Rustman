use super::CaptureOptions;
use crate::{
    documents::{DocumentKey, StorageError},
    domain::WorkspaceId,
    records::{RecordSelector, RecordSnapshotScope},
};

pub(super) fn scope(
    workspace: WorkspaceId,
    options: CaptureOptions,
) -> Result<RecordSnapshotScope, StorageError> {
    let mut selectors = vec![
        RecordSelector::Key(DocumentKey::new("native-http-defaults", workspace.to_string())?),
        RecordSelector::Key(DocumentKey::new(
            "native-workspaces",
            workspace.to_string(),
        )?),
        RecordSelector::Key(DocumentKey::new(
            "native-run-profiles",
            workspace.to_string(),
        )?),
        RecordSelector::NamespacePrefix(format!("native-members/{workspace}/")),
    ];
    for namespace in [
        "native-collection",
        "native-collection-notes",
        "native-request",
        "native-payload-examples",
        "native-service-event-presets",
        "native-network-service-profiles",
        "native-request-location",
        "native-environment",
    ] {
        selectors.push(RecordSelector::Namespace(format!(
            "{namespace}/{workspace}"
        )));
    }
    if options.recovery {
        selectors.push(RecordSelector::Namespace(format!(
            "native-draft/{workspace}"
        )));
        selectors.push(RecordSelector::Key(DocumentKey::new(
            "native-desktop",
            workspace.to_string(),
        )?));
    }
    if options.history {
        selectors.push(RecordSelector::Namespace(format!(
            "native-history/{workspace}"
        )));
        selectors.push(RecordSelector::Key(DocumentKey::new(
            "native-runner-reports",
            workspace.to_string(),
        )?));
    }
    if options.host_state {
        selectors.push(RecordSelector::Key(DocumentKey::new(
            "native-gui-session",
            workspace.to_string(),
        )?));
    }
    Ok(RecordSnapshotScope { selectors })
}

pub(super) fn includes(scope: &RecordSnapshotScope, key: &DocumentKey) -> bool {
    scope.selectors.iter().any(|selector| match selector {
        RecordSelector::Namespace(namespace) => key.namespace() == namespace,
        RecordSelector::NamespacePrefix(prefix) => key.namespace().starts_with(prefix),
        RecordSelector::Key(expected) => key == expected,
    })
}
