use super::DesktopWorkspace;
use crate::{
    documents::StorageError,
    exchange::{
        invalid, ConflictPolicy, CredentialPolicy, ExchangeCollection, ExchangeDocument,
        ExchangeEntry, ExchangeEnvironment, ExchangePlan, ExchangeRequest, MAX_EXCHANGE_MUTATIONS,
    },
    runner::{profiles::RunProfileRepository, RunProfile},
    workflow_bundle::{Bundle, Profile, Rules},
};
use rustman_domain::{runner_rules::RequestRules, RunProfileId};
use std::collections::{HashMap, HashSet};
impl DesktopWorkspace {
    pub async fn export_workflow_bundle(
        &self,
        selected: &[RunProfileId],
        policy: CredentialPolicy,
    ) -> Result<String, StorageError> {
        let set = self.run_profiles().await?;
        if selected.is_empty()
            || selected.len() > 64
            || selected.iter().collect::<HashSet<_>>().len() != selected.len()
        {
            return Err(invalid("Select 1-64 unique profiles"));
        }
        let profiles = selected
            .iter()
            .map(|id| {
                set.profiles
                    .iter()
                    .find(|p| p.id == *id)
                    .ok_or_else(|| invalid("Profile no longer exists"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let p = self.application.projection().await?;
        let requests = profiles
            .iter()
            .flat_map(|p| p.request_ids.iter().copied())
            .collect::<HashSet<_>>();
        let defaults = self.http_defaults().load().await?.configuration;
        for request in &requests { defaults.require_standalone(*request)?; }
        let environments = profiles
            .iter()
            .filter_map(|p| p.environment)
            .collect::<HashSet<_>>();
        let mut collections = profiles
            .iter()
            .map(|p| p.collection)
            .collect::<HashSet<_>>();
        for request in &p.requests {
            if requests.contains(&request.saved.request_id) {
                collections.extend(request.collection_id);
            }
        }
        loop {
            let mut parents = vec![];
            for id in &collections {
                parents.extend(
                    p.collections
                        .iter()
                        .find(|c| c.value.id == *id)
                        .ok_or_else(|| invalid("Missing collection"))?
                        .value
                        .parent_id,
                );
            }
            let old = collections.len();
            collections.extend(parents);
            if old == collections.len() {
                break;
            }
        }
        let collection_ids = p
            .collections
            .iter()
            .filter(|c| collections.contains(&c.value.id))
            .enumerate()
            .map(|(i, c)| (c.value.id, i as u32))
            .collect::<HashMap<_, _>>();
        let request_ids = p
            .requests
            .iter()
            .filter(|r| requests.contains(&r.saved.request_id))
            .enumerate()
            .map(|(i, r)| (r.saved.request_id, i as u32))
            .collect::<HashMap<_, _>>();
        let env_ids = p
            .environments
            .iter()
            .filter(|e| environments.contains(&e.value.id))
            .enumerate()
            .map(|(i, e)| (e.value.id, i as u32))
            .collect::<HashMap<_, _>>();
        if request_ids.len() != requests.len() || env_ids.len() != environments.len() {
            return Err(invalid("Profile has stale request/environment references"));
        }
        let mut data = ExchangeDocument {
            format: "rustman-collections".into(),
            version: 1,
            credentials_included: false,
            collections: p
                .collections
                .iter()
                .filter(|c| collections.contains(&c.value.id))
                .map(|c| ExchangeCollection {
                    id: collection_ids[&c.value.id],
                    parent: c.value.parent_id.map(|id| collection_ids[&id]),
                    name: c.value.name.clone(),
                })
                .collect(),
            requests: p
                .requests
                .iter()
                .filter(|r| requests.contains(&r.saved.request_id))
                .map(|r| ExchangeRequest {
                    collection: r.collection_id.map(|id| collection_ids[&id]),
                    definition: r.saved.definition.clone(),
                })
                .collect(),
            environments: p
                .environments
                .iter()
                .filter(|e| environments.contains(&e.value.id))
                .map(|e| ExchangeEnvironment {
                    name: e.value.name.clone(),
                    entries: e
                        .value
                        .entries
                        .iter()
                        .map(|e| ExchangeEntry {
                            key: e.key.clone(),
                            value: e.value.clone(),
                            enabled: e.enabled,
                        })
                        .collect(),
                })
                .collect(),
        };
        let excluded_authentication = if policy == CredentialPolicy::Exclude {
            data.requests
                .iter()
                .enumerate()
                .filter(|(_, r)| crate::workflow_bundle::has_saved_authentication(&r.definition))
                .map(|(i, _)| i as u32)
                .collect()
        } else {
            vec![]
        };
        data.apply_policy(policy);
        data.invalidate_local_tls();
        Bundle {
            format: "rustman-workflow".into(),
            version: 2,
            data,
            excluded_authentication,
            profiles: profiles
                .into_iter()
                .map(|p| Profile {
                    fixtures: p.fixtures.clone(),
                    name: p.name.clone(),
                    collection: collection_ids[&p.collection],
                    requests: p.request_ids.iter().map(|id| request_ids[id]).collect(),
                    environment: p.environment.map(|id| env_ids[&id]),
                    options: p.options.clone(),
                    rules: p
                        .rules
                        .iter()
                        .map(|r| Rules {
                            request: request_ids[&r.request_id],
                            rules: r.rules.clone(),
                        })
                        .collect(),
                })
                .collect(),
        }
        .encode()
    }
    pub async fn preview_workflow_import(
        &self,
        input: &str,
        policy: ConflictPolicy,
        grpc: Option<&crate::grpc::GrpcService>,
    ) -> Result<(ExchangePlan, Vec<RunProfileId>), StorageError> {
        let bundle = Bundle::parse(input)?;
        for profile in &bundle.profiles {
            for id in &profile.requests {
                crate::runner::request_support(
                    &bundle.data.requests[*id as usize].definition,
                    grpc,
                )
                .map_err(invalid)?;
            }
        }
        let requirements = bundle.requirements();
        let mut plan = self
            .preview_collection_import(&bundle.data.encode()?, policy)
            .await?;
        let mut profiles = vec![];
        for profile in bundle.profiles {
            let value = RunProfile {
                fixtures: profile.fixtures,
                id: RunProfileId::new(),
                name: profile.name,
                collection: plan.imported.collections[&profile.collection],
                request_ids: profile
                    .requests
                    .iter()
                    .map(|i| plan.imported.requests[*i as usize])
                    .collect(),
                environment: profile
                    .environment
                    .map(|i| plan.imported.environments[i as usize]),
                options: profile.options,
                rules: profile
                    .rules
                    .into_iter()
                    .map(|r| RequestRules {
                        request_id: plan.imported.requests[r.request as usize],
                        rules: r.rules,
                    })
                    .collect(),
            };
            value.validate().map_err(|e| invalid(&e))?;
            profiles.push(value);
        }
        let ids = profiles.iter().map(|p| p.id).collect();
        plan.preview.profiles = profiles.len();
        plan.preview.requirements = requirements;
        plan.mutations.push(
            RunProfileRepository::new(self.workspace_id, self.records.clone())
                .append_mutation(profiles)
                .await?,
        );
        if plan.mutations.len() > MAX_EXCHANGE_MUTATIONS
            || plan
                .mutations
                .iter()
                .map(|m| m.value.as_ref().map_or(0, String::len))
                .sum::<usize>()
                > 4 * 1024 * 1024
        {
            return Err(invalid("Workflow bundle exceeds atomic transaction budget"));
        }
        Ok((plan, ids))
    }
}
