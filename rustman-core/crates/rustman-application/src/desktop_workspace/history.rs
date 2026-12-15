//! Reuse is an explicit draft operation, separate from inspection and execution.
use super::*;
use rustman_domain::{
    CredentialId, ExecutionId,
    authentication::SessionAuthorization,
    request::{Authorization, ProtocolDefinition},
};

impl DesktopWorkspace {
    pub async fn prepare_history_delete(
        &self,
        scope: crate::history::HistoryDeleteScope,
        include_starred: bool,
    ) -> Result<crate::history::HistoryDeletePlan, StorageError> {
        self.application
            .history()
            .prepare_delete(scope, include_starred)
            .await
    }

    pub async fn apply_history_delete(
        &self,
        plan: &crate::history::HistoryDeletePlan,
    ) -> Result<(), StorageError> {
        self.application.history().apply_delete(plan).await
    }

    pub async fn reconcile_history_delete(
        &self,
        plan: &crate::history::HistoryDeletePlan,
    ) -> Result<crate::history::HistoryDeleteResolution, StorageError> {
        self.application.history().reconcile_delete(plan).await
    }
    pub async fn reuse_history(
        &mut self,
        id: ExecutionId,
        expected: RecordRevision,
    ) -> Result<RequestId, StorageError> {
        let record = self.inspect_history(id).await?;
        if record.revision != expected {
            return Err(StorageError::Conflict);
        }
        let mut definition = record.value.request;
        if matches!(definition.protocol, ProtocolDefinition::Industrial(_)) {
            return Err(StorageError::InvalidInput(
                "Industrial history does not yet map to a saved client editor".into(),
            ));
        }
        if let ProtocolDefinition::Http(http) = &mut definition.protocol {
            match &mut http.auth {
                Authorization::ApiKey(config) => config.credential = CredentialId::new(),
                Authorization::OAuth(config) => config.credential = CredentialId::new(),
                _ => {}
            }
        }
        if let Some(security) = definition.protocol.http_security_mut() {
            match security.authentication.as_mut() {
                Some(SessionAuthorization::ApiKey(config)) => {
                    config.credential = CredentialId::new()
                }
                Some(SessionAuthorization::OAuth(config)) => {
                    config.credential = CredentialId::new()
                }
                None => {}
            }
        }
        self.create_definition(definition).await
    }
}
