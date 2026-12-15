//! Versioned logical JSON archives. Inspection never opens files or executes saved content.
use super::snapshot::{MAX_CAPTURE_BYTES, MAX_RECORDS, MAX_VALUE_BYTES};
use super::{inventory, CaptureOptions, HostStateValidator, WorkspaceCapture};
use crate::{
    documents::{DocumentKey, StorageError},
    domain::{catalog::Environment, request::RequestDefinition, WorkspaceId},
    records::{RecordRevision, RecordSnapshot, StoredRecord},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::Write;

pub const MAX_ARCHIVE_BYTES: usize = 16 * 1024 * 1024;
pub const ARCHIVE_WARNING: &str = "This archive is plaintext, not an encrypted vault. Portable mode removes known credential fields and environment values, not secrets in arbitrary URLs, bodies, scripts, notes, custom headers or file paths. External files and runtime credentials are not included. Inspection and restore never start services or execute requests.";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArchivePolicy {
    #[default]
    Portable,
    Plaintext,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Archive {
    format: String,
    version: u32,
    sha256: String,
    payload: Payload,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Payload {
    workspace: WorkspaceId,
    options: CaptureOptions,
    policy: ArchivePolicy,
    #[serde(deserialize_with = "decode_records")]
    records: Vec<ArchiveRecord>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ArchiveRecord {
    namespace: String,
    key: String,
    revision: RecordRevision,
    value: String,
}

/// Validated data, not permission to overwrite a database or activate a workspace.
#[derive(Debug)]
pub struct ArchiveInspection {
    capture: WorkspaceCapture,
    policy: ArchivePolicy,
}

impl ArchiveInspection {
    pub fn capture(&self) -> &WorkspaceCapture {
        &self.capture
    }
    pub fn policy(&self) -> ArchivePolicy {
        self.policy
    }

    pub async fn parse(
        input: &str,
        host: Option<&dyn HostStateValidator>,
    ) -> Result<Self, StorageError> {
        if input.len() > MAX_ARCHIVE_BYTES {
            return Err(invalid());
        }
        let archive: Archive = serde_json::from_str(input).map_err(|_| invalid())?;
        if archive.format != "rustman-workspace"
            || archive.version != 1
            || archive.sha256 != checksum(&archive.payload)?
        {
            return Err(invalid());
        }
        let Payload {
            workspace,
            options,
            policy,
            records,
        } = archive.payload;
        if policy == ArchivePolicy::Portable {
            if options != CaptureOptions::default() {
                return Err(invalid());
            }
            // A forged portable label is not trusted, even with a recomputed checksum.
            for record in &records {
                let mut sanitized = record.clone();
                redact(&mut sanitized)?;
                if serde_json::from_str::<serde_json::Value>(&record.value)
                    .map_err(|_| invalid())?
                    != serde_json::from_str::<serde_json::Value>(&sanitized.value)
                        .map_err(|_| invalid())?
                {
                    return Err(invalid());
                }
            }
        }
        let snapshot = RecordSnapshot {
            records: records
                .into_iter()
                .map(|r| {
                    Ok((
                        DocumentKey::new(r.namespace, r.key)?,
                        StoredRecord {
                            revision: r.revision,
                            value: Some(r.value),
                        },
                    ))
                })
                .collect::<Result<_, StorageError>>()?,
        };
        let capture = WorkspaceCapture::from_snapshot(snapshot, workspace, options, host).await?;
        Ok(Self { capture, policy })
    }
}

impl WorkspaceCapture {
    /// Full plaintext requires an explicit policy argument; default policy is portable.
    pub fn encode_archive(&self, policy: ArchivePolicy) -> Result<String, StorageError> {
        let options = if policy == ArchivePolicy::Portable {
            CaptureOptions::default()
        } else {
            self.options
        };
        let scope = inventory::scope(self.summary.workspace, options)?;
        let mut records = Vec::new();
        for (key, stored) in self.records.rows() {
            if !inventory::includes(&scope, key) {
                continue;
            }
            let mut record = ArchiveRecord {
                namespace: key.namespace().to_owned(),
                key: key.key().to_owned(),
                revision: stored.revision,
                value: stored.value.clone().ok_or_else(invalid)?,
            };
            if policy == ArchivePolicy::Portable {
                redact(&mut record)?;
            }
            records.push(record);
        }
        let payload = Payload {
            workspace: self.summary.workspace,
            options,
            policy,
            records,
        };
        let archive = Archive {
            format: "rustman-workspace".into(),
            version: 1,
            sha256: checksum(&payload)?,
            payload,
        };
        String::from_utf8(encode(&archive)?).map_err(|_| invalid())
    }
}

fn redact(record: &mut ArchiveRecord) -> Result<(), StorageError> {
    if record.namespace == "native-http-defaults" {
        let mut defaults: crate::http_defaults::HttpDefaultsDocument = serde_json::from_str(&record.value).map_err(|_| invalid())?;
        defaults.redact_portable();
        record.value = serde_json::to_string(&defaults).map_err(|_| invalid())?;
    } else if record.namespace.starts_with("native-request/") {
        let mut document: serde_json::Value =
            serde_json::from_str(&record.value).map_err(|_| invalid())?;
        let mut definition: RequestDefinition =
            serde_json::from_value(document.get("definition").ok_or_else(invalid)?.clone())
                .map_err(|_| invalid())?;
        crate::exchange::exclude_credentials(&mut definition);
        document["definition"] = serde_json::to_value(definition).map_err(|_| invalid())?;
        record.value = serde_json::to_string(&document).map_err(|_| invalid())?;
    } else if record.namespace.starts_with("native-environment/") {
        let mut document: serde_json::Value =
            serde_json::from_str(&record.value).map_err(|_| invalid())?;
        let mut environment: Environment =
            serde_json::from_value(document.get("value").ok_or_else(invalid)?.clone())
                .map_err(|_| invalid())?;
        for entry in &mut environment.entries {
            entry.value.clear();
            entry.enabled = false;
        }
        document["value"] = serde_json::to_value(environment).map_err(|_| invalid())?;
        record.value = serde_json::to_string(&document).map_err(|_| invalid())?;
    }
    Ok(())
}

fn checksum(payload: &Payload) -> Result<String, StorageError> {
    Ok(hex::encode(Sha256::digest(encode(payload)?)))
}

fn invalid() -> StorageError {
    StorageError::InvalidDocument
}

fn decode_records<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<ArchiveRecord>, D::Error> {
    struct RecordsVisitor;
    impl<'de> serde::de::Visitor<'de> for RecordsVisitor {
        type Value = Vec<ArchiveRecord>;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("bounded workspace records")
        }
        fn visit_seq<A: serde::de::SeqAccess<'de>>(
            self,
            mut sequence: A,
        ) -> Result<Self::Value, A::Error> {
            let mut records = Vec::new();
            let mut bytes = 0;
            while let Some(record) = sequence.next_element::<ArchiveRecord>()? {
                bytes += record.namespace.len() + record.key.len() + record.value.len();
                if records.len() == MAX_RECORDS
                    || record.value.len() > MAX_VALUE_BYTES
                    || bytes > MAX_CAPTURE_BYTES
                {
                    return Err(serde::de::Error::custom("Workspace record limits exceeded"));
                }
                records.push(record);
            }
            Ok(records)
        }
    }
    deserializer.deserialize_seq(RecordsVisitor)
}

/// Stop serialization at the encoded limit rather than allocating an oversized archive first.
fn encode(value: &impl Serialize) -> Result<Vec<u8>, StorageError> {
    struct Bounded(Vec<u8>);
    impl Write for Bounded {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            if bytes.len() > MAX_ARCHIVE_BYTES.saturating_sub(self.0.len()) {
                return Err(std::io::Error::other(
                    "Workspace archive exceeds its encoded byte limit",
                ));
            }
            self.0.extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut output = Bounded(Vec::new());
    serde_json::to_writer(&mut output, value).map_err(|_| invalid())?;
    Ok(output.0)
}
