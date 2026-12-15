//! Bounded recent scenario summaries; no inputs, payloads or execution permission.
use super::super::reports::{MAX_ARCHIVE_BYTES, MAX_RECENT_RUNS};
use super::ScenarioReport;
use crate::{
    documents::{DocumentKey, StorageError},
    records::{RecordMutation, RecordRevision, RecordStoreHandle},
};
use rustman_domain::WorkspaceId;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Archive {
    version: u32,
    workspace: WorkspaceId,
    reports: Vec<ScenarioReport>,
}
pub struct ScenarioReportRepository {
    workspace: WorkspaceId,
    records: RecordStoreHandle,
}
impl ScenarioReportRepository {
    pub fn new(workspace: WorkspaceId, records: RecordStoreHandle) -> Self {
        Self { workspace, records }
    }
    fn key(&self) -> DocumentKey {
        DocumentKey::new("native-scenario-archive", self.workspace.to_string())
            .expect("workspace key")
    }
    async fn read(&self) -> Result<(Vec<ScenarioReport>, Option<RecordRevision>), StorageError> {
        let rows = self.records.read(&[self.key()]).await?;
        let [row] = rows.as_slice() else {
            return Err(StorageError::InvalidDocument);
        };
        let revision = row.as_ref().map(|r| r.revision);
        let Some(text) = row.as_ref().and_then(|r| r.value.as_deref()) else {
            return Ok((vec![], revision));
        };
        if text.len() > MAX_ARCHIVE_BYTES {
            return Err(StorageError::InvalidDocument);
        }
        let archive: Archive =
            serde_json::from_str(text).map_err(|_| StorageError::InvalidDocument)?;
        if archive.version != 1
            || archive.workspace != self.workspace
            || archive.reports.len() > MAX_RECENT_RUNS
        {
            return Err(StorageError::InvalidDocument);
        }
        let mut ids = std::collections::HashSet::new();
        for report in &archive.reports {
            report.validate()?;
            if report.report.workspace != self.workspace || !ids.insert(report.report.id) {
                return Err(StorageError::InvalidDocument);
            }
        }
        Ok((archive.reports, revision))
    }
    pub async fn list(&self) -> Result<Vec<ScenarioReport>, StorageError> {
        self.read().await.map(|(reports, _)| reports)
    }
    pub async fn latest(&self) -> Result<Option<ScenarioReport>, StorageError> {
        Ok(self.list().await?.into_iter().next())
    }
    pub async fn save(&self, report: &ScenarioReport) -> Result<(), StorageError> {
        report.validate()?;
        if report.report.workspace != self.workspace {
            return Err(StorageError::InvalidDocument);
        }
        let (mut reports, revision) = self.read().await?;
        if let Some(old) = reports.iter().find(|old| old.report.id == report.report.id) {
            return if serde_json::to_string(old).ok() == serde_json::to_string(report).ok() {
                Ok(())
            } else {
                Err(StorageError::Conflict)
            };
        }
        reports.insert(0, report.clone());
        reports.truncate(MAX_RECENT_RUNS);
        let value = loop {
            let value = serde_json::to_string(&Archive {
                version: 1,
                workspace: self.workspace,
                reports: reports.clone(),
            })
            .map_err(|_| StorageError::InvalidDocument)?;
            if value.len() <= MAX_ARCHIVE_BYTES {
                break value;
            }
            if reports.len() <= 1 {
                return Err(StorageError::InvalidInput(
                    "Scenario summary exceeds 2 MiB".into(),
                ));
            }
            reports.pop();
        };
        let ack = self
            .records
            .commit(&[RecordMutation {
                key: self.key(),
                expected_revision: revision,
                value: Some(value),
            }])
            .await?;
        if ack.len() != 1 {
            return Err(StorageError::Protocol(
                "Scenario summary acknowledgement is uncertain".into(),
            ));
        }
        Ok(())
    }
}
