use super::{collections::member_key, *};
use rustman_domain::{catalog::Member, CollectionId, RequestId};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RequestLocation {
    pub(crate) workspace_id: WorkspaceId,
    pub(crate) request_id: RequestId,
    pub(crate) collection_id: Option<CollectionId>,
}

pub(crate) fn location_key(workspace: WorkspaceId, request: RequestId) -> DocumentKey {
    key(format!("native-request-location/{workspace}"), request)
}

impl WorkspaceCatalog {
    pub async fn request_collection(
        &self,
        workspace: WorkspaceId,
        id: RequestId,
    ) -> Result<Option<CollectionId>, StorageError> {
        let location: Versioned<RequestLocation> =
            self.required(&location_key(workspace, id)).await?;
        if location.value.workspace_id != workspace || location.value.request_id != id {
            return Err(StorageError::InvalidDocument);
        }
        Ok(location.value.collection_id)
    }

    /// The request repository commits this plan together with the definition and draft retirement.
    pub(crate) async fn request_save_plan(
        &self,
        workspace: WorkspaceId,
        request: RequestId,
        destination: Option<Option<CollectionId>>,
    ) -> Result<Vec<RecordMutation>, StorageError> {
        let scope = self.workspace(workspace).await?;
        let key = location_key(workspace, request);
        let record = self.raw(&key).await?;
        let location: Option<RequestLocation> = record
            .as_ref()
            .and_then(|r| r.value.as_deref())
            .map(decode)
            .transpose()?;
        if location
            .as_ref()
            .is_some_and(|loc| loc.workspace_id != workspace || loc.request_id != request)
        {
            return Err(StorageError::InvalidDocument);
        }
        let previous = location.as_ref().and_then(|loc| loc.collection_id);
        let destination = destination.unwrap_or(previous);
        if let Some(id) = destination {
            self.collection(workspace, id).await?;
        }
        let member = Member::Request { id: request };
        let mut plan = vec![workspace_mutation(&scope)?];
        if location.is_some() {
            let old_key = member_key(workspace, previous, &member);
            let old_revision = self.checked_member(&old_key, &member).await?;
            if destination == previous {
                return Ok(plan);
            }
            plan.push(retired(old_key, old_revision));
        }
        let new_key = member_key(workspace, destination, &member);
        let new_revision = self.vacant_revision(&new_key).await?;
        plan.push(mutation(new_key, new_revision, &member)?);
        plan.push(mutation(
            key,
            record.map(|r| r.revision),
            &RequestLocation {
                workspace_id: workspace,
                request_id: request,
                collection_id: destination,
            },
        )?);
        Ok(plan)
    }

    pub(crate) async fn request_delete_plan(
        &self,
        workspace: WorkspaceId,
        request: RequestId,
    ) -> Result<Vec<RecordMutation>, StorageError> {
        let scope = self.workspace(workspace).await?;
        let key = location_key(workspace, request);
        let location: Versioned<RequestLocation> = self.required(&key).await?;
        if location.value.workspace_id != workspace || location.value.request_id != request {
            return Err(StorageError::InvalidDocument);
        }
        let member = Member::Request { id: request };
        let member_key = member_key(workspace, location.value.collection_id, &member);
        let version = self.checked_member(&member_key, &member).await?;
        let mut plan = vec![
            workspace_mutation(&scope)?,
            retired(key, location.revision),
            retired(member_key, version),
        ];
        if let Some(defaults) = crate::http_defaults::HttpDefaultsRepository::new(workspace, self.store.clone()).removal(member).await? {
            plan.push(defaults);
        }
        Ok(plan)
    }
}
