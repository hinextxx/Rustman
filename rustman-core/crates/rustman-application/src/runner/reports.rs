//! Bounded terminal summaries. Restoring these records cannot execute network work.
use super::{RunReport, MAX_STEPS};
use crate::{
    documents::{DocumentKey, StorageError},
    records::{RecordMutation, RecordRevision, RecordStoreHandle},
};
use rustman_domain::WorkspaceId;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
mod junit;
pub use junit::export_junit;

pub const MAX_RECENT_RUNS: usize = 10;
pub const MAX_ARCHIVE_BYTES: usize = 2 * 1024 * 1024;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Archive {
    version: u32,
    workspace: WorkspaceId,
    reports: Vec<RunReport>,
}
pub struct RunReportRepository {
    workspace: WorkspaceId,
    records: RecordStoreHandle,
}
impl RunReportRepository {
    pub fn new(workspace: WorkspaceId, records: RecordStoreHandle) -> Self {
        Self { workspace, records }
    }
    fn key(&self) -> DocumentKey {
        DocumentKey::new("native-runner-reports", self.workspace.to_string())
            .expect("valid workspace key")
    }
    async fn read(&self) -> Result<(Vec<RunReport>, Option<RecordRevision>), StorageError> {
        let records = self.records.read(&[self.key()]).await?;
        let [record] = records.as_slice() else {
            return Err(StorageError::InvalidDocument);
        };
        let revision = record.as_ref().map(|r| r.revision);
        let Some(value) = record.as_ref().and_then(|r| r.value.as_deref()) else {
            return Ok((Vec::new(), revision));
        };
        if value.len() > MAX_ARCHIVE_BYTES {
            return Err(StorageError::InvalidDocument);
        }
        let archive: Archive =
            serde_json::from_str(value).map_err(|_| StorageError::InvalidDocument)?;
        if archive.version != 1
            || archive.workspace != self.workspace
            || archive.reports.len() > MAX_RECENT_RUNS
        {
            return Err(StorageError::InvalidDocument);
        }
        let mut ids = HashSet::new();
        for report in &archive.reports {
            validate(report, self.workspace)?;
            if !ids.insert(report.id) {
                return Err(StorageError::InvalidDocument);
            }
        }
        Ok((archive.reports, revision))
    }
    pub async fn list(&self) -> Result<Vec<RunReport>, StorageError> {
        self.read().await.map(|(reports, _)| reports)
    }
    pub async fn save(&self, report: &RunReport) -> Result<(), StorageError> {
        validate(report, self.workspace)?;
        let (mut reports, revision) = self.read().await?;
        if let Some(old) = reports.iter().find(|r| r.id == report.id) {
            return if old == report {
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
                    "Runner summary exceeds 2 MiB".into(),
                ));
            }
            reports.pop();
        };
        let revisions = self
            .records
            .commit(&[RecordMutation {
                key: self.key(),
                expected_revision: revision,
                value: Some(value),
            }])
            .await?;
        if revisions.len() != 1 {
            return Err(StorageError::Protocol(
                "Runner summary acknowledgment is uncertain; reload before retrying".into(),
            ));
        }
        Ok(())
    }
}

pub fn validate(report: &RunReport, workspace: WorkspaceId) -> Result<(), StorageError> {
    validate_ordered(report, workspace, true)
}

pub(super) fn validate_ordered(report: &RunReport, workspace: WorkspaceId, unique_requests: bool) -> Result<(), StorageError> {
    let invalid = || StorageError::InvalidDocument;
    if !((report.version == 1 && report.dataset_rows == 0)
        || (report.version == 2
            && (1..=super::inputs::MAX_DATASET_ROWS as u16).contains(&report.dataset_rows)))
        || report.workspace != workspace
        || report.results.is_empty()
        || report.results.len() > MAX_STEPS
        || report.options.iterations == 0
    {
        return Err(invalid());
    }
    let iterations = usize::from(report.options.iterations);
    let rows = usize::from(report.dataset_rows).max(1);
    let count = report.results.len() / iterations / rows;
    report.options.validate(count).map_err(|_| invalid())?;
    if count * iterations * rows != report.results.len() {
        return Err(invalid());
    }
    rustman_domain::catalog::validate_name(&report.name).map_err(|_| invalid())?;
    let mut first_ids = HashSet::new();
    for (i, row) in report.results.iter().enumerate() {
        rustman_domain::catalog::validate_name(&row.name).map_err(|_| invalid())?;
        if row.iteration != ((i / count) % iterations + 1) as u16
            || row.dataset_row
                != (report.dataset_rows > 0).then_some((i / (count * iterations) + 1) as u16)
            || row.detail.len() > 128
            || row.rules.len() > 32
            || row.rules.iter().any(|r| r.index >= 16)
            || row.rules.iter().enumerate().any(|(i, r)| {
                row.rules[..i]
                    .iter()
                    .any(|old| old.kind == r.kind && old.index == r.index)
            })
            || row.passed_tests.saturating_add(row.failed_tests) > 4096
            || row
                .http_status
                .is_some_and(|code| !(100..=599).contains(&code))
            || row
                .grpc_status
                .is_some_and(|code| !(0..=16).contains(&code))
            || (matches!(
                row.protocol,
                super::RunProtocol::Grpc | super::RunProtocol::WebSocket | super::RunProtocol::Mqtt | super::RunProtocol::Sse | super::RunProtocol::SocketIo | super::RunProtocol::Industrial | super::RunProtocol::Serial | super::RunProtocol::Tcp | super::RunProtocol::Udp | super::RunProtocol::Coap
            ) && row.http_status.is_some())
            || (row.protocol != super::RunProtocol::Grpc && row.grpc_status.is_some())
            || (unique_requests && i < count && !first_ids.insert(row.request_id))
            || row.request_id != report.results[i % count].request_id
        {
            return Err(invalid());
        }
    }
    Ok(())
}

/// Summaries deliberately omit request inputs, response bodies and diagnostic text.
pub fn export_report(report: &RunReport) -> Result<String, StorageError> {
    validate(report, report.workspace)?;
    let json = serde_json::to_string_pretty(
        &serde_json::json!({"format":"rustman-run-report","version":1,"report":report}),
    )
    .map_err(|_| StorageError::InvalidDocument)?;
    if json.len() > MAX_ARCHIVE_BYTES {
        return Err(StorageError::InvalidInput(
            "Runner report exceeds 2 MiB".into(),
        ));
    }
    Ok(json)
}
