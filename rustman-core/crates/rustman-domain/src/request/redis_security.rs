//! Redis authoring stores opaque local references. Credentials never enter a definition.
use crate::{tls::TlsProfileRef, CredentialId};
use serde::{Deserialize, Serialize};

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RedisCredentialRef {
    pub id: CredentialId,
    #[serde(with = "origin")]
    pub origin: String,
}

impl std::fmt::Debug for RedisCredentialRef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RedisCredentialRef")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

impl RedisCredentialRef {
    pub fn validate_for_save(&self) -> Result<(), &'static str> {
        if self.id == CredentialId::UNAVAILABLE {
            return Err("Redis credentials require a non-nil identity");
        }
        origin::validate(&self.origin)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RedisSecuritySelection {
    pub tls_profile: TlsProfileRef,
    pub authentication: Option<RedisCredentialRef>,
}

impl RedisSecuritySelection {
    pub fn validate_for_save(&self) -> Result<(), &'static str> {
        if let Some(reference) = &self.authentication {
            if reference.id == CredentialId::UNAVAILABLE
                && self.tls_profile == TlsProfileRef::Unavailable
            {
                return origin::validate(&reference.origin);
            }
            reference.validate_for_save()?;
        }
        Ok(())
    }

    pub fn invalidate_local_references(&mut self) {
        self.tls_profile = TlsProfileRef::Unavailable;
        if let Some(reference) = &mut self.authentication {
            reference.id = CredentialId::UNAVAILABLE;
        }
    }
}

mod origin {
    use serde::{Deserialize, Deserializer, Serializer};

    pub(super) fn validate(value: &str) -> Result<(), &'static str> {
        let address = value
            .strip_prefix("rediss://")
            .filter(|s| s.len() <= 2048 && !s.contains('%'))
            .and_then(|s| s.parse::<std::net::SocketAddr>().ok())
            .filter(|address| address.port() != 0)
            .ok_or("Redis credentials require an exact rediss://IP:port origin")?;
        if value != format!("rediss://{address}") {
            return Err("Redis credential origin must be canonical");
        }
        Ok(())
    }

    pub fn serialize<S: Serializer>(value: &str, serializer: S) -> Result<S::Ok, S::Error> {
        validate(value).map_err(serde::ser::Error::custom)?;
        serializer.serialize_str(value)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
        let value = String::deserialize(deserializer)?;
        validate(&value).map_err(serde::de::Error::custom)?;
        Ok(value)
    }
}

pub(super) mod endpoint {
    use serde::{Deserialize, Deserializer, Serializer};

    pub(in crate::request) const UNAVAILABLE: &str = "[Redis endpoint unavailable]";

    // Incomplete drafts and plaintext templates remain editable. Never archive
    // userinfo, URI query parameters or encoded credentials as endpoint text.
    pub(in crate::request) fn validate(value: &str) -> Result<(), &'static str> {
        if value == UNAVAILABLE {
            return Err("Replace the unavailable Redis endpoint before saving or connecting");
        }
        if value.len() > 2048
            || value.contains(['@', '?', '#', '%'])
            || value.chars().any(char::is_control)
        {
            return Err(
                "Use a Redis endpoint without inline credentials, escapes or query parameters",
            );
        }
        Ok(())
    }

    pub fn serialize<S: Serializer>(value: &str, serializer: S) -> Result<S::Ok, S::Error> {
        validate(value).map_err(serde::ser::Error::custom)?;
        serializer.serialize_str(value)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
        let value = String::deserialize(deserializer)?;
        if value.len() > 2048 {
            return Err(serde::de::Error::custom(
                "Redis endpoint exceeds 2048 bytes",
            ));
        }
        // Older editors accepted arbitrary bounded endpoint text. Keep the
        // record readable without displaying or reserializing unsafe values.
        Ok(if validate(&value).is_err() {
            UNAVAILABLE.to_owned()
        } else {
            value
        })
    }
}
