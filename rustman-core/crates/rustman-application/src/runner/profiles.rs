//! Workspace-scoped, bounded profiles with optimistic conflict detection.
use super::RunProfile;
use crate::{
    documents::{DocumentKey, StorageError},
    domain::{RunProfileId, WorkspaceId},
    records::{RecordMutation, RecordRevision, RecordStoreHandle},
};
use serde::{Deserialize, Serialize};

pub const MAX_PROFILES: usize = 64;
pub const MAX_PROFILE_BYTES: usize = 2 * 1024 * 1024;

#[derive(Clone, Debug, Default)]
pub struct ProfileSet {
    pub revision: Option<RecordRevision>,
    pub profiles: Vec<RunProfile>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Archive {
    version: u32,
    workspace: WorkspaceId,
    profiles: Vec<RunProfile>,
}
pub struct RunProfileRepository {
    workspace: WorkspaceId,
    records: RecordStoreHandle,
}
impl RunProfileRepository {
    pub fn new(workspace: WorkspaceId, records: RecordStoreHandle) -> Self {
        Self { workspace, records }
    }
    fn key(&self) -> DocumentKey {
        DocumentKey::new("native-run-profiles", self.workspace.to_string()).expect("valid key")
    }
    pub async fn list(&self) -> Result<ProfileSet, StorageError> {
        let records = self.records.read(&[self.key()]).await?;
        let [record] = records.as_slice() else {
            return Err(StorageError::InvalidDocument);
        };
        let revision = record.as_ref().map(|r| r.revision);
        let Some(value) = record.as_ref().and_then(|r| r.value.as_ref()) else {
            return Ok(ProfileSet {
                revision,
                profiles: vec![],
            });
        };
        if value.len() > MAX_PROFILE_BYTES {
            return Err(StorageError::InvalidDocument);
        }
        let archive: Archive =
            serde_json::from_str(value).map_err(|_| StorageError::InvalidDocument)?;
        if archive.version != 1 || archive.workspace != self.workspace {
            return Err(StorageError::InvalidDocument);
        }
        validate_profiles(&archive.profiles).map_err(|_| StorageError::InvalidDocument)?;
        Ok(ProfileSet {
            revision,
            profiles: archive.profiles,
        })
    }
    pub async fn save(
        &self,
        profile: RunProfile,
        expected: Option<RecordRevision>,
    ) -> Result<ProfileSet, StorageError> {
        profile.validate().map_err(StorageError::InvalidInput)?;
        super::fixtures::validate_fixtures(&profile.fixtures).map_err(StorageError::InvalidInput)?;
        let mut set = self.list().await?;
        if set.revision != expected {
            return Err(StorageError::Conflict);
        }
        if let Some(old) = set.profiles.iter_mut().find(|p| p.id == profile.id) {
            *old = profile;
        } else {
            set.profiles.push(profile);
        }
        self.write(set).await
    }
    pub async fn delete(
        &self,
        id: RunProfileId,
        expected: Option<RecordRevision>,
    ) -> Result<ProfileSet, StorageError> {
        let mut set = self.list().await?;
        if set.revision != expected {
            return Err(StorageError::Conflict);
        }
        let index = set
            .profiles
            .iter()
            .position(|p| p.id == id)
            .ok_or_else(|| StorageError::InvalidInput("Run profile no longer exists".into()))?;
        set.profiles.remove(index);
        self.write(set).await
    }
    pub(crate) async fn append_mutation(
        &self,
        profiles: Vec<RunProfile>,
    ) -> Result<RecordMutation, StorageError> {
        let mut set = self.list().await?;
        set.profiles.extend(profiles);
        validate_profiles(&set.profiles)?;
        let value = serde_json::to_string(&Archive {
            version: 1,
            workspace: self.workspace,
            profiles: set.profiles,
        })
        .map_err(|_| StorageError::InvalidDocument)?;
        if value.len() > MAX_PROFILE_BYTES {
            return Err(StorageError::InvalidInput(
                "Run profiles exceed 2 MiB".into(),
            ));
        }
        Ok(RecordMutation {
            key: self.key(),
            expected_revision: set.revision,
            value: Some(value),
        })
    }
    async fn write(&self, mut set: ProfileSet) -> Result<ProfileSet, StorageError> {
        validate_profiles(&set.profiles)?;
        let value = serde_json::to_string(&Archive {
            version: 1,
            workspace: self.workspace,
            profiles: set.profiles.clone(),
        })
        .map_err(|_| StorageError::InvalidDocument)?;
        if value.len() > MAX_PROFILE_BYTES {
            return Err(StorageError::InvalidInput(
                "Run profiles exceed 2 MiB".into(),
            ));
        }
        let revisions = self
            .records
            .commit(&[RecordMutation {
                key: self.key(),
                expected_revision: set.revision,
                value: Some(value),
            }])
            .await?;
        let [revision] = revisions.as_slice() else {
            return Err(StorageError::Protocol(
                "Profile save acknowledgment is uncertain; reload before retrying".into(),
            ));
        };
        set.revision = Some(*revision);
        Ok(set)
    }
}
fn validate_profiles(profiles: &[RunProfile]) -> Result<(), StorageError> {
    if profiles.len() > MAX_PROFILES {
        return Err(StorageError::InvalidInput(
            "At most 64 run profiles per workspace".into(),
        ));
    }
    let mut ids = std::collections::HashSet::new();
    for profile in profiles {
        profile.validate().map_err(StorageError::InvalidInput)?;
        super::fixtures::validate_fixtures(&profile.fixtures).map_err(StorageError::InvalidInput)?;
        if !ids.insert(profile.id) {
            return Err(StorageError::InvalidDocument);
        }
    }
    Ok(())
}
