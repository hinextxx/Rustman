//! Declarative HTTP defaults. Resolution never edits a request or opens a transport.
use crate::{
    catalog::{WorkspaceCatalog, workspace_mutation},
    documents::{DocumentKey, StorageError},
    domain::{
        CollectionId, RequestId, WorkspaceId,
        authentication::SessionAuthorization,
        catalog::{Collection, MAX_COLLECTION_DEPTH},
        request::{Authorization, HttpDefinition, InputRow},
    },
    environment::TemplateContext,
    records::{RecordMutation, RecordRevision, RecordStoreHandle},
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use url::Url;

pub(crate) mod exchange;

pub const MAX_DEFAULTS_BYTES: usize = 256 * 1024;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DefaultsMode {
    Inherit,
    #[default]
    Override,
    Disabled,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequestHttpDefaults {
    pub headers: DefaultsMode,
    pub authentication: DefaultsMode,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CollectionHttpDefaults {
    /// An exact literal origin, checked against the final templated request URL.
    pub origin: String,
    pub headers: Vec<InputRow>,
    pub authentication: Option<SessionAuthorization>,
}

impl std::fmt::Debug for CollectionHttpDefaults {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CollectionHttpDefaults")
            .field("header_count", &self.headers.len())
            .field("has_authentication", &self.authentication.is_some())
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HttpDefaultsDocument {
    #[serde(deserialize_with = "unique_map")]
    pub collections: HashMap<CollectionId, CollectionHttpDefaults>,
    #[serde(deserialize_with = "unique_map")]
    pub requests: HashMap<RequestId, RequestHttpDefaults>,
}

fn unique_map<'de, D, K, V>(deserializer: D) -> Result<HashMap<K, V>, D::Error>
where
    D: serde::Deserializer<'de>,
    K: Deserialize<'de> + Eq + std::hash::Hash,
    V: Deserialize<'de>,
{
    struct Visitor<K, V>(std::marker::PhantomData<(K, V)>);
    impl<'de, K: Deserialize<'de> + Eq + std::hash::Hash, V: Deserialize<'de>>
        serde::de::Visitor<'de> for Visitor<K, V>
    {
        type Value = HashMap<K, V>;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("up to 1024 unique HTTP defaults owners")
        }
        fn visit_map<A: serde::de::MapAccess<'de>>(
            self,
            mut access: A,
        ) -> Result<Self::Value, A::Error> {
            let mut values = HashMap::new();
            while let Some((key, value)) = access.next_entry()? {
                if values.len() == 1024 || values.insert(key, value).is_some() {
                    return Err(serde::de::Error::custom(
                        "Duplicate or excessive HTTP defaults owners",
                    ));
                }
            }
            Ok(values)
        }
    }
    deserializer.deserialize_map(Visitor(std::marker::PhantomData))
}

#[derive(Clone, Debug, Default)]
pub struct StoredHttpDefaults {
    pub revision: Option<RecordRevision>,
    pub configuration: HttpDefaultsDocument,
}

#[derive(Clone, Debug)]
pub struct HttpDefaultsMovePreview {
    pub workspace_revision: RecordRevision,
    pub affected_http_requests: usize,
    /// Bounded names and source metadata; no header values or credential material.
    pub descriptions: Vec<String>,
}

/// Names and origins only; values and credentials are intentionally excluded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DefaultsSources {
    pub headers: BTreeMap<String, Option<CollectionId>>,
    pub authentication: Option<CollectionId>,
    pub mode: RequestHttpDefaults,
}

pub struct ResolvedHttpDefaults {
    pub http: HttpDefinition,
    pub sources: DefaultsSources,
}

/// Captured by the application owner before execution; evaluated again after scripts.
#[derive(Clone)]
pub struct HttpDefaultsPlan {
    pub configuration: HttpDefaultsDocument,
    pub request: RequestId,
    pub parent: Option<CollectionId>,
    pub collections: Vec<Collection>,
}

impl HttpDefaultsPlan {
    pub fn apply(
        &self,
        definition: &crate::domain::request::RequestDefinition,
        environment: TemplateContext,
    ) -> Result<(crate::domain::request::RequestDefinition, DefaultsSources), StorageError> {
        let crate::domain::request::ProtocolDefinition::Http(http) = &definition.protocol else {
            return Err(invalid(
                "Collection HTTP defaults cannot apply to another protocol",
            ));
        };
        let context = environment.with_precedence(
            definition
                .variables
                .iter()
                .filter(|row| row.enabled)
                .map(|row| (row.key.as_str(), row.value.as_str())),
        );
        let resolved = self.configuration.resolve(
            self.request,
            self.parent,
            &self.collections,
            http,
            &context,
        )?;
        let mut definition = definition.clone();
        definition.protocol = crate::domain::request::ProtocolDefinition::Http(resolved.http);
        Ok((definition, resolved.sources))
    }
}

fn invalid(message: &str) -> StorageError {
    StorageError::InvalidInput(message.into())
}

fn origin(value: &str) -> Result<String, StorageError> {
    let parsed =
        Url::parse(value).map_err(|_| invalid("HTTP defaults require a valid HTTP(S) URL"))?;
    if !matches!(parsed.scheme(), "http" | "https")
        || parsed.host_str().is_none()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
    {
        return Err(invalid(
            "HTTP defaults require an HTTP(S) origin without user information",
        ));
    }
    Ok(parsed.origin().ascii_serialization())
}

impl CollectionHttpDefaults {
    pub fn validate(&self) -> Result<(), StorageError> {
        if self.origin.len() > 2048 || self.origin != origin(&self.origin)? {
            return Err(invalid(
                "Enter a canonical literal origin without path, query or trailing slash",
            ));
        }
        if self.headers.len() > 64 {
            return Err(invalid("A collection supports at most 64 default headers"));
        }
        let mut names = HashSet::new();
        for header in &self.headers {
            let name = header.key.to_ascii_lowercase();
            if name.is_empty()
                || name.len() > 128
                || !name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
                || !names.insert(name.clone())
                || header.value.len() > 4096
                || header.value.chars().any(|c| c.is_control() && c != '\t')
            {
                return Err(invalid(
                    "Default header names must be unique HTTP tokens; values are limited to 4096 bytes without control characters",
                ));
            }
            if matches!(
                name.as_str(),
                "authorization"
                    | "proxy-authorization"
                    | "cookie"
                    | "host"
                    | "connection"
                    | "content-length"
                    | "transfer-encoding"
                    | "te"
                    | "trailer"
                    | "upgrade"
            ) {
                return Err(invalid(
                    "Authentication, cookie, routing and hop-by-hop headers cannot be collection defaults",
                ));
            }
        }
        if let Some(auth) = &self.authentication {
            match auth {
                SessionAuthorization::ApiKey(config) => {
                    if config.key.is_empty()
                        || config.key.len() > 128
                        || !config
                            .key
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
                    {
                        return Err(invalid("The default API key name is invalid"));
                    }
                }
                SessionAuthorization::OAuth(config) => {
                    if config.resource_origin != self.origin {
                        return Err(invalid(
                            "Default OAuth resource origin must match the collection origin",
                        ));
                    }
                }
            }
        }
        Ok(())
    }
}

impl HttpDefaultsDocument {
    pub fn require_standalone(&self, request: RequestId) -> Result<(), StorageError> {
        if self
            .requests
            .get(&request)
            .is_some_and(|config| *config != RequestHttpDefaults::default())
        {
            return Err(invalid(
                "Collection HTTP defaults are not qualified for Runner or workflow bundles; use the REST editor or set both defaults modes to Override",
            ));
        }
        Ok(())
    }
    pub fn validate_owners(
        &self,
        projection: &crate::workspace::WorkspaceProjection,
    ) -> Result<(), StorageError> {
        self.validate()?;
        if self
            .collections
            .keys()
            .any(|id| !projection.collections.iter().any(|c| c.value.id == *id))
            || self.requests.keys().any(|id| {
                !projection.requests.iter().any(|r| {
                    r.saved.request_id == *id
                        && matches!(
                            r.saved.definition.protocol,
                            crate::domain::request::ProtocolDefinition::Http(_)
                        )
                })
            })
        {
            return Err(StorageError::InvalidDocument);
        }
        Ok(())
    }

    pub fn redact_portable(&mut self) {
        for defaults in self.collections.values_mut() {
            for header in &mut defaults.headers {
                header.value.clear();
                header.enabled = false;
            }
            // A workspace archive retains configuration identities, never session values.
            // Redaction must be idempotent so archive validation can reapply it.
        }
    }

    pub fn validate(&self) -> Result<(), StorageError> {
        if self.collections.len() + self.requests.len() > 1024 {
            return Err(invalid("HTTP defaults exceed 1024 configured items"));
        }
        for defaults in self.collections.values() {
            defaults.validate()?;
        }
        if serde_json::to_vec(self)
            .map_err(|_| StorageError::InvalidDocument)?
            .len()
            > MAX_DEFAULTS_BYTES
        {
            return Err(invalid("HTTP defaults exceed 256 KiB"));
        }
        Ok(())
    }

    pub fn resolve(
        &self,
        request: RequestId,
        parent: Option<CollectionId>,
        collections: &[Collection],
        http: &HttpDefinition,
        context: &TemplateContext,
    ) -> Result<ResolvedHttpDefaults, StorageError> {
        self.validate()?;
        let mode = self.requests.get(&request).cloned().unwrap_or_default();
        let mut resolved = http.clone();
        let mut sources = DefaultsSources {
            headers: BTreeMap::new(),
            authentication: None,
            mode: mode.clone(),
        };
        let mut chain = Vec::new();
        let mut cursor = parent;
        let mut visited = HashSet::new();
        while let Some(id) = cursor {
            if !visited.insert(id) || visited.len() > MAX_COLLECTION_DEPTH {
                return Err(invalid("Invalid collection ancestry for HTTP defaults"));
            }
            let collection = collections
                .iter()
                .find(|c| c.id == id)
                .ok_or(StorageError::NotFound)?;
            if let Some(defaults) = self.collections.get(&id) {
                chain.push((id, defaults));
            }
            cursor = collection.parent_id;
        }
        let mut inherited = Vec::<InputRow>::new();
        let mut authentication = None;
        for (id, defaults) in chain.into_iter().rev() {
            let uses_headers =
                mode.headers == DefaultsMode::Inherit && !defaults.headers.is_empty();
            let uses_auth =
                mode.authentication == DefaultsMode::Inherit && defaults.authentication.is_some();
            if uses_headers || uses_auth {
                let url = context.resolve(&http.url).map_err(|_| {
                    invalid("Resolve the request URL before applying collection defaults")
                })?;
                if origin(&url)? != defaults.origin {
                    return Err(invalid(
                        "Collection defaults do not match the effective request origin",
                    ));
                }
                // A custom header may contain a secret; do not forward it across redirects.
                resolved.policy.follow_redirects = false;
            }
            if uses_headers {
                for header in &defaults.headers {
                    inherited.retain(|row| !row.key.eq_ignore_ascii_case(&header.key));
                    let name = header.key.to_ascii_lowercase();
                    sources.headers.remove(&name);
                    if header.enabled {
                        inherited.push(header.clone());
                        sources.headers.insert(name, Some(id));
                    }
                }
            }
            if uses_auth {
                authentication = defaults.authentication.clone();
                sources.authentication = Some(id);
            }
        }
        resolved.headers = match mode.headers {
            DefaultsMode::Disabled => Vec::new(),
            DefaultsMode::Override => http.headers.clone(),
            DefaultsMode::Inherit => {
                for header in &http.headers {
                    inherited.retain(|row| !row.key.eq_ignore_ascii_case(&header.key));
                    sources.headers.remove(&header.key.to_ascii_lowercase());
                }
                inherited.extend(http.headers.iter().filter(|h| h.enabled).cloned());
                inherited
            }
        };
        for header in resolved.headers.iter().filter(|h| h.enabled) {
            sources
                .headers
                .entry(header.key.to_ascii_lowercase())
                .or_insert(None);
        }
        resolved.auth = match mode.authentication {
            DefaultsMode::Override => http.auth.clone(),
            DefaultsMode::Disabled => Authorization::None,
            DefaultsMode::Inherit => match authentication {
                Some(SessionAuthorization::ApiKey(config)) => Authorization::ApiKey(config),
                Some(SessionAuthorization::OAuth(config)) => Authorization::OAuth(config),
                None => Authorization::None,
            },
        };
        if mode.authentication != DefaultsMode::Override
            && resolved
                .headers
                .iter()
                .any(|h| h.enabled && h.key.eq_ignore_ascii_case("authorization"))
        {
            return Err(invalid(
                "Remove the manual Authorization header before inheriting or disabling authentication",
            ));
        }
        Ok(ResolvedHttpDefaults {
            http: resolved,
            sources,
        })
    }
}

pub struct HttpDefaultsRepository {
    workspace: WorkspaceId,
    records: RecordStoreHandle,
}

impl HttpDefaultsRepository {
    pub fn new(workspace: WorkspaceId, records: RecordStoreHandle) -> Self {
        Self { workspace, records }
    }

    pub(crate) fn key(&self) -> Result<DocumentKey, StorageError> {
        DocumentKey::new("native-http-defaults", self.workspace.to_string())
    }

    pub async fn load(&self) -> Result<StoredHttpDefaults, StorageError> {
        let records = self.records.read(&[self.key()?]).await?;
        let record = records.first().and_then(Option::as_ref);
        let configuration = match record.and_then(|r| r.value.as_deref()) {
            Some(value) if value.len() <= MAX_DEFAULTS_BYTES => {
                serde_json::from_str::<HttpDefaultsDocument>(value)
                    .map_err(|_| StorageError::InvalidDocument)?
            }
            Some(_) => return Err(StorageError::InvalidDocument),
            None => HttpDefaultsDocument::default(),
        };
        configuration.validate()?;
        Ok(StoredHttpDefaults {
            revision: record.map(|r| r.revision),
            configuration,
        })
    }

    pub async fn save(
        &self,
        input: &StoredHttpDefaults,
    ) -> Result<StoredHttpDefaults, StorageError> {
        input.configuration.validate()?;
        let catalog = WorkspaceCatalog::new(self.records.clone());
        let workspace = catalog.workspace(self.workspace).await?;
        for id in input.configuration.collections.keys() {
            catalog.collection(self.workspace, *id).await?;
        }
        let requests = crate::requests::RequestWorkspace::new(self.workspace, self.records.clone());
        for id in input.configuration.requests.keys() {
            let request = requests
                .load_saved(*id)
                .await?
                .ok_or(StorageError::NotFound)?;
            if !matches!(
                request.definition.protocol,
                crate::domain::request::ProtocolDefinition::Http(_)
            ) {
                return Err(invalid("HTTP defaults can only target saved HTTP requests"));
            }
        }
        let revisions = self
            .records
            .commit(&[
                workspace_mutation(&workspace)?,
                RecordMutation {
                    key: self.key()?,
                    expected_revision: input.revision,
                    value: Some(
                        serde_json::to_string(&input.configuration)
                            .map_err(|_| StorageError::InvalidDocument)?,
                    ),
                },
            ])
            .await?;
        Ok(StoredHttpDefaults {
            revision: Some(*revisions.get(1).ok_or(StorageError::InvalidDocument)?),
            configuration: input.configuration.clone(),
        })
    }

    /// Included in the catalog owner's existing transaction and workspace fence.
    pub(crate) async fn removal(
        &self,
        item: crate::domain::catalog::Member,
    ) -> Result<Option<RecordMutation>, StorageError> {
        let mut stored = self.load().await?;
        let removed = match item {
            crate::domain::catalog::Member::Collection { id } => {
                stored.configuration.collections.remove(&id).is_some()
            }
            crate::domain::catalog::Member::Request { id } => {
                stored.configuration.requests.remove(&id).is_some()
            }
        };
        if !removed {
            return Ok(None);
        }
        Ok(Some(self.mutation(&stored)?))
    }

    pub(crate) fn mutation(
        &self,
        input: &StoredHttpDefaults,
    ) -> Result<RecordMutation, StorageError> {
        input.configuration.validate()?;
        Ok(RecordMutation {
            key: self.key()?,
            expected_revision: input.revision,
            value: Some(
                serde_json::to_string(&input.configuration)
                    .map_err(|_| StorageError::InvalidDocument)?,
            ),
        })
    }
}
