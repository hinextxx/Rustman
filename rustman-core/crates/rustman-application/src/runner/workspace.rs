use super::DesktopWorkspace;
use crate::{
    documents::StorageError,
    domain::{CollectionId, EnvironmentId, RequestId},
    runner::{RunCandidate, RunCatalog, RunOptions, RunPlan, RunRequest},
    workspace::WorkspaceProjection,
};
use std::collections::HashSet;

fn scope(
    projection: &WorkspaceProjection,
    collection: CollectionId,
) -> Result<(String, HashSet<CollectionId>), StorageError> {
    let name = projection
        .collections
        .iter()
        .find(|c| c.value.id == collection)
        .ok_or_else(|| StorageError::InvalidInput("Collection no longer exists".into()))?
        .value
        .name
        .clone();
    let mut ids = HashSet::from([collection]);
    loop {
        let children: Vec<_> = projection
            .collections
            .iter()
            .filter(|c| c.value.parent_id.is_some_and(|p| ids.contains(&p)))
            .map(|c| c.value.id)
            .collect();
        let old = ids.len();
        ids.extend(children);
        if old == ids.len() {
            break;
        }
    }
    Ok((name, ids))
}
impl DesktopWorkspace {
    pub fn scenario_reports(&self) -> crate::runner::scenario::reports::ScenarioReportRepository {
        crate::runner::scenario::reports::ScenarioReportRepository::new(self.workspace_id, self.records.clone())
    }
    pub fn scenario_repository(&self) -> crate::runner::scenario::profiles::ScenarioRepository {
        crate::runner::scenario::profiles::ScenarioRepository::new(self.workspace_id, self.records.clone())
    }

    pub async fn save_scenario(
        &self,
        profile: rustman_domain::scenario::ScenarioProfile,
        expected: Option<crate::records::RecordRevision>,
        grpc: Option<&crate::grpc::GrpcService>,
    ) -> Result<crate::runner::scenario::profiles::ScenarioProfiles, StorageError> {
        self.capture_scenario(profile.clone(), grpc).await?;
        self.scenario_repository().save(profile, expected).await
    }

    pub async fn run_profiles(&self) -> Result<crate::runner::profiles::ProfileSet, StorageError> {
        crate::runner::profiles::RunProfileRepository::new(self.workspace_id, self.records.clone())
            .list()
            .await
    }
    pub async fn save_run_profile(
        &self,
        profile: crate::runner::RunProfile,
        expected: Option<crate::records::RecordRevision>,
        grpc: Option<&crate::grpc::GrpcService>,
    ) -> Result<crate::runner::profiles::ProfileSet, StorageError> {
        profile.validate().map_err(StorageError::InvalidInput)?;
        let mut plan = self
            .capture_run(
                profile.collection,
                &profile.request_ids,
                profile.environment,
                profile.options.clone(),
                grpc,
            )
            .await?;
        plan.apply_rules(&profile.rules)
            .map_err(StorageError::InvalidInput)?;
        plan.set_fixtures(profile.fixtures.clone()).map_err(StorageError::InvalidInput)?;
        crate::runner::profiles::RunProfileRepository::new(self.workspace_id, self.records.clone())
            .save(profile, expected)
            .await
    }
    pub async fn delete_run_profile(
        &self,
        id: crate::domain::RunProfileId,
        expected: Option<crate::records::RecordRevision>,
    ) -> Result<crate::runner::profiles::ProfileSet, StorageError> {
        crate::runner::profiles::RunProfileRepository::new(self.workspace_id, self.records.clone())
            .delete(id, expected)
            .await
    }
    pub async fn capture_profile(
        &self,
        id: crate::domain::RunProfileId,
        grpc: Option<&crate::grpc::GrpcService>,
    ) -> Result<RunPlan, StorageError> {
        let set = self.run_profiles().await?;
        let profile = set
            .profiles
            .iter()
            .find(|p| p.id == id)
            .ok_or_else(|| StorageError::InvalidInput("Run profile no longer exists".into()))?;
        let mut plan = self
            .capture_run(
                profile.collection,
                &profile.request_ids,
                profile.environment,
                profile.options.clone(),
                grpc,
            )
            .await?;
        plan.apply_rules(&profile.rules)
            .map_err(StorageError::InvalidInput)?;
        plan.set_fixtures(profile.fixtures.clone()).map_err(StorageError::InvalidInput)?;
        Ok(plan)
    }
    pub async fn recent_runs(&self) -> Result<Vec<crate::runner::RunReport>, StorageError> {
        crate::runner::reports::RunReportRepository::new(self.workspace_id, self.records.clone())
            .list()
            .await
    }
    pub async fn save_run_report(
        &self,
        report: &crate::runner::RunReport,
    ) -> Result<(), StorageError> {
        crate::runner::reports::RunReportRepository::new(self.workspace_id, self.records.clone())
            .save(report)
            .await
    }
    pub async fn runner_catalog(
        &self,
        collection: CollectionId,
        grpc: Option<&crate::grpc::GrpcService>,
    ) -> Result<RunCatalog, StorageError> {
        let p = self.application.projection().await?;
        let defaults = self.http_defaults().load().await?.configuration;
        let (name, ids) = scope(&p, collection)?;
        let mut requests: Vec<_> = p
            .requests
            .iter()
            .filter(|r| r.collection_id.is_some_and(|c| ids.contains(&c)))
            .map(|r| RunCandidate {
                protocol: crate::runner::protocols::protocol_kind(&r.saved.definition),
                id: r.saved.request_id,
                name: r.saved.definition.name.clone(),
                supported: defaults.require_standalone(r.saved.request_id).is_ok() && crate::runner::request_support(&r.saved.definition, grpc).is_ok(),
                unsupported_reason: defaults.require_standalone(r.saved.request_id).err().map(|e| e.to_string())
                    .or_else(|| crate::runner::request_support(&r.saved.definition, grpc).err().map(str::to_string)),
            })
            .collect();
        requests.sort_by(|a, b| {
            a.name
                .cmp(&b.name)
                .then_with(|| a.id.to_string().cmp(&b.id.to_string()))
        });
        if requests.len() > crate::runner::MAX_REQUESTS {
            return Err(StorageError::InvalidInput(
                "Runner supports collections with at most 100 saved requests".into(),
            ));
        }
        Ok(RunCatalog {
            collection,
            name,
            requests,
        })
    }
    pub async fn capture_run(
        &self,
        collection: CollectionId,
        ordered: &[RequestId],
        environment: Option<EnvironmentId>,
        options: RunOptions,
        grpc: Option<&crate::grpc::GrpcService>,
    ) -> Result<RunPlan, StorageError> {
        self.capture_run_mode(collection, ordered, environment, options, grpc, false).await
    }
    pub(crate) async fn capture_run_mode(
        &self,
        collection: CollectionId,
        ordered: &[RequestId],
        environment: Option<EnvironmentId>,
        options: RunOptions,
        grpc: Option<&crate::grpc::GrpcService>,
        scenario: bool,
    ) -> Result<RunPlan, StorageError> {
        options
            .validate(if scenario { ordered.len().max(1) } else { ordered.len() })
            .map_err(StorageError::InvalidInput)?;
        let p = self.application.projection().await?;
        let defaults = self.http_defaults().load().await?.configuration;
        let (name, ids) = scope(&p, collection)?;
        let mut seen = HashSet::new();
        let mut requests = Vec::new();
        let mut bytes = 0;
        for id in ordered {
            defaults.require_standalone(*id)?;
            if !seen.insert(*id) {
                return Err(StorageError::InvalidInput(
                    "Duplicate runner request".into(),
                ));
            }
            let saved = &p
                .requests
                .iter()
                .find(|r| {
                    r.saved.request_id == *id && r.collection_id.is_some_and(|c| ids.contains(&c))
                })
                .ok_or_else(|| {
                    StorageError::InvalidInput(
                        "Request no longer belongs to this collection".into(),
                    )
                })?
                .saved;
            if !(scenario && matches!(saved.definition.protocol, rustman_domain::request::ProtocolDefinition::Serial(_) | rustman_domain::request::ProtocolDefinition::Tcp(_) | rustman_domain::request::ProtocolDefinition::Udp(_) | rustman_domain::request::ProtocolDefinition::Coap(_) | rustman_domain::request::ProtocolDefinition::Sse(_) | rustman_domain::request::ProtocolDefinition::SocketIo(_) | rustman_domain::request::ProtocolDefinition::Graphql(_) | rustman_domain::request::ProtocolDefinition::Grpc(_))) {
                crate::runner::request_support(&saved.definition, grpc)
                    .map_err(|message| StorageError::InvalidInput(message.into()))?;
            }
            bytes += serde_json::to_vec(&saved.definition)
                .map_err(|_| StorageError::InvalidDocument)?
                .len();
            if bytes > 8 * 1024 * 1024 {
                return Err(StorageError::InvalidInput(
                    "Runner inputs exceed 8 MiB".into(),
                ));
            }
            requests.push(RunRequest {
                rules: Default::default(),
                id: *id,
                definition: saved.definition.clone(),
            });
        }
        let environment = environment
            .map(|id| {
                p.environments
                    .iter()
                    .find(|e| e.value.id == id)
                    .cloned()
                    .ok_or_else(|| {
                        StorageError::InvalidInput("Environment no longer exists".into())
                    })
            })
            .transpose()?;
        Ok(RunPlan {
            dataset: vec![],
            fixtures: vec![],
            workspace: self.workspace_id,
            collection,
            name,
            requests,
            environment,
            options,
        })
    }
}
