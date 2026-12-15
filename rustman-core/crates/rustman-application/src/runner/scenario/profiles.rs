//! Scenario records use the existing optimistic workspace record boundary.
use super::ScenarioProfile;
use crate::{
    documents::{DocumentKey, StorageError},
    records::{RecordMutation, RecordRevision, RecordStoreHandle},
};
use rustman_domain::{RunProfileId, WorkspaceId};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default)]
pub struct ScenarioProfiles {
    pub revision: Option<RecordRevision>,
    pub profiles: Vec<ScenarioProfile>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Document {
    version: u32,
    workspace: WorkspaceId,
    profiles: Vec<ScenarioProfile>,
}

pub struct ScenarioRepository {
    workspace: WorkspaceId,
    records: RecordStoreHandle,
}

impl ScenarioRepository {
    pub fn new(workspace: WorkspaceId, records: RecordStoreHandle) -> Self {
        Self { workspace, records }
    }
    fn key(&self) -> DocumentKey {
        DocumentKey::new("native-scenario-profiles", self.workspace.to_string())
            .expect("workspace key")
    }
    pub async fn list(&self) -> Result<ScenarioProfiles, StorageError> {
        let records = self.records.read(&[self.key()]).await?;
        let [record] = records.as_slice() else {
            return Err(StorageError::InvalidDocument);
        };
        let revision = record.as_ref().map(|r| r.revision);
        let Some(text) = record.as_ref().and_then(|r| r.value.as_ref()) else {
            return Ok(ScenarioProfiles {
                revision,
                profiles: vec![],
            });
        };
        if text.len() > super::super::profiles::MAX_PROFILE_BYTES {
            return Err(StorageError::InvalidDocument);
        }
        let document: Document =
            serde_json::from_str(text).map_err(|_| StorageError::InvalidDocument)?;
        if document.version != 1 || document.workspace != self.workspace {
            return Err(StorageError::InvalidDocument);
        }
        validate(&document.profiles)?;
        Ok(ScenarioProfiles {
            revision,
            profiles: document.profiles,
        })
    }
    pub async fn save(
        &self,
        profile: ScenarioProfile,
        expected: Option<RecordRevision>,
    ) -> Result<ScenarioProfiles, StorageError> {
        profile.validate().map_err(StorageError::InvalidInput)?;
        let mut current = self.list().await?;
        if current.revision != expected {
            return Err(StorageError::Conflict);
        }
        match current.profiles.iter_mut().find(|p| p.id == profile.id) {
            Some(previous) => *previous = profile,
            None => current.profiles.push(profile),
        }
        self.write(current).await
    }
    pub async fn delete(
        &self,
        id: RunProfileId,
        expected: Option<RecordRevision>,
    ) -> Result<ScenarioProfiles, StorageError> {
        let mut current = self.list().await?;
        if current.revision != expected {
            return Err(StorageError::Conflict);
        }
        let index = current
            .profiles
            .iter()
            .position(|p| p.id == id)
            .ok_or_else(|| StorageError::InvalidInput("Scenario no longer exists".into()))?;
        current.profiles.remove(index);
        self.write(current).await
    }
    pub(crate) async fn append_mutation(&self, profile: ScenarioProfile) -> Result<RecordMutation, StorageError> {
        let mut current = self.list().await?;
        if current.profiles.iter().any(|p|p.id == profile.id) {
            return Err(StorageError::Conflict);
        }
        current.profiles.push(profile);
        self.mutation(&current)
    }
    fn mutation(&self, current: &ScenarioProfiles) -> Result<RecordMutation, StorageError> {
        validate(&current.profiles)?;
        let value = serde_json::to_string(&Document {
            version: 1,
            workspace: self.workspace,
            profiles: current.profiles.clone(),
        })
        .map_err(|_| StorageError::InvalidDocument)?;
        if value.len() > super::super::profiles::MAX_PROFILE_BYTES {
            return Err(StorageError::InvalidInput(
                "Scenario profiles exceed 2 MiB".into(),
            ));
        }
        Ok(RecordMutation {
                key: self.key(),
                expected_revision: current.revision,
                value: Some(value),
        })
    }
    async fn write(&self, mut current: ScenarioProfiles) -> Result<ScenarioProfiles, StorageError> {
        let revisions = self.records.commit(&[self.mutation(&current)?]).await?;
        let [revision] = revisions.as_slice() else {
            return Err(StorageError::Protocol(
                "Scenario save acknowledgement is uncertain; reload before retrying".into(),
            ));
        };
        current.revision = Some(*revision);
        Ok(current)
    }
}

fn validate(profiles: &[ScenarioProfile]) -> Result<(), StorageError> {
    if profiles.len() > super::super::profiles::MAX_PROFILES {
        return Err(StorageError::InvalidInput(
            "At most 64 scenarios per workspace".into(),
        ));
    }
    let mut ids = std::collections::HashSet::new();
    for profile in profiles {
        profile.validate().map_err(StorageError::InvalidInput)?;
        if !ids.insert(profile.id) {
            return Err(StorageError::InvalidDocument);
        }
    }
    Ok(())
}
