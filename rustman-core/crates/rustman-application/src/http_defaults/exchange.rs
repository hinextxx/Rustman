//! Portable defaults use file-local indexes, never database or credential identities.
use super::*;
use crate::exchange::{CredentialPolicy, ExchangeDocument, ExchangePlan, MAX_EXCHANGE_BYTES};

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PortableDefaults {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    collection_notes: Vec<(u32, String)>,
    collections: Vec<(u32, CollectionHttpDefaults)>,
    requests: Vec<(usize, RequestHttpDefaults)>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    authoring: Vec<(usize, crate::requests::RequestAuthoring)>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    format: String,
    version: u32,
    data: ExchangeDocument,
    http_defaults: PortableDefaults,
}

pub(crate) fn encode(
    data: &ExchangeDocument,
    defaults: &HttpDefaultsDocument,
    collection_ids: &HashMap<CollectionId, u32>,
    request_ids: &[RequestId],
    policy: CredentialPolicy,
    authoring: Vec<(usize, crate::requests::RequestAuthoring)>,
    collection_notes: Vec<(u32, String)>,
) -> Result<String, StorageError> {
    let mut portable = PortableDefaults { authoring, collection_notes, ..Default::default() };
    for (id, config) in &defaults.collections {
        if let Some(index) = collection_ids.get(id) {
            let mut config = config.clone();
            if let Some(auth) = &mut config.authentication {
                auth.invalidate_local_references();
            }
            if policy == CredentialPolicy::Exclude {
                for header in &mut config.headers {
                    header.value.clear();
                    header.enabled = false;
                }
            }
            portable.collections.push((*index, config));
        }
    }
    portable.collections.sort_by_key(|(index, _)| *index);
    for (index, id) in request_ids.iter().enumerate() {
        if let Some(config) = defaults.requests.get(id) {
            portable.requests.push((index, config.clone()));
        }
    }
    if portable.collections.is_empty() && portable.requests.is_empty() && portable.authoring.is_empty() && portable.collection_notes.is_empty() {
        return data.encode();
    }
    let encoded = serde_json::to_string_pretty(&Envelope {
        format: "rustman-collections-http-defaults".into(),
        version: 1,
        data: data.clone(),
        http_defaults: portable,
    })
    .map_err(|_| StorageError::InvalidDocument)?;
    if encoded.len() > MAX_EXCHANGE_BYTES {
        return Err(invalid("Native exchange file exceeds 2 MiB"));
    }
    Ok(encoded)
}

pub(crate) fn decode(input: &str) -> Result<(String, PortableDefaults), StorageError> {
    if input.len() > MAX_EXCHANGE_BYTES {
        return Err(invalid("Native exchange file exceeds 2 MiB"));
    }
    // The base parser remains strict; neither path accepts unknown or duplicate fields.
    if let Ok(mut envelope) = serde_json::from_str::<Envelope>(input) {
        if envelope.format != "rustman-collections-http-defaults" || envelope.version != 1 {
            return Err(StorageError::InvalidDocument);
        }
        let mut collections = HashSet::new();
        let mut requests = HashSet::new();
        for (id, config) in &mut envelope.http_defaults.collections {
            if !collections.insert(*id) || !envelope.data.collections.iter().any(|c| c.id == *id) {
                return Err(StorageError::InvalidDocument);
            }
            config.validate()?;
            if let Some(auth) = &mut config.authentication {
                auth.invalidate_local_references();
            }
            if !envelope.data.credentials_included {
                for header in &mut config.headers {
                    header.value.clear();
                    header.enabled = false;
                }
            }
        }
        for (index, _) in &envelope.http_defaults.requests {
            if !requests.insert(*index)
                || !envelope.data.requests.get(*index).is_some_and(|r| {
                    matches!(
                        r.definition.protocol,
                        crate::domain::request::ProtocolDefinition::Http(_)
                    )
                })
            {
                return Err(StorageError::InvalidDocument);
            }
        }
        let mut noted = HashSet::new();
        for (id, text) in &envelope.http_defaults.collection_notes {
            if !noted.insert(*id) || !envelope.data.collections.iter().any(|c| c.id == *id) || text.is_empty() {
                return Err(StorageError::InvalidDocument);
            }
            crate::notes::validate(text)?;
        }
        let mut authored = HashSet::new();
        for (index, notes) in &envelope.http_defaults.authoring {
            if !authored.insert(*index) { return Err(StorageError::InvalidDocument); }
            let definition = &envelope.data.requests.get(*index).ok_or(StorageError::InvalidDocument)?.definition;
            notes.validate(definition)?;
        }
        return Ok((envelope.data.encode()?, envelope.http_defaults));
    }
    Ok((input.to_string(), PortableDefaults::default()))
}

pub(crate) async fn append_import(
    repository: &HttpDefaultsRepository,
    plan: &mut ExchangePlan,
    input: PortableDefaults,
) -> Result<(), StorageError> {
    if input.collections.is_empty() && input.requests.is_empty() && input.authoring.is_empty() && input.collection_notes.is_empty() {
        return Ok(());
    }
    let notes_repository = crate::notes::CollectionNotesRepository::new(repository.workspace, repository.records.clone());
    for (index, text) in input.collection_notes {
        let id = *plan.imported.collections.get(&index).ok_or(StorageError::InvalidDocument)?;
        plan.mutations.push(notes_repository.mutation(id, None, &text)?);
    }
    for (index, notes) in input.authoring {
        let id = plan.imported.requests.get(index).ok_or(StorageError::InvalidDocument)?.to_string();
        let mutation = plan.mutations.iter_mut().find(|m| m.key.namespace().starts_with("native-request/") && m.key.key() == id).ok_or(StorageError::InvalidDocument)?;
        crate::requests::attach_authoring(mutation, notes)?;
    }
    let mut stored = repository.load().await?;
    for (index, config) in input.collections {
        let id = plan
            .imported
            .collections
            .get(&index)
            .ok_or(StorageError::InvalidDocument)?;
        stored.configuration.collections.insert(*id, config);
    }
    for (index, config) in input.requests {
        let id = plan
            .imported
            .requests
            .get(index)
            .ok_or(StorageError::InvalidDocument)?;
        stored.configuration.requests.insert(*id, config);
    }
    plan.mutations.push(repository.mutation(&stored)?);
    if plan.mutations.len() > crate::exchange::MAX_EXCHANGE_MUTATIONS
        || plan
            .mutations
            .iter()
            .map(|m| m.value.as_ref().map_or(0, String::len))
            .sum::<usize>()
            > 4 * 1024 * 1024
    {
        return Err(invalid(
            "Native exchange exceeds the atomic transaction budget",
        ));
    }
    plan.preview.requirements.push("HTTP defaults included; header values follow the credential policy. Session credentials and local TLS references must be supplied again. No execution occurs.".into());
    Ok(())
}
