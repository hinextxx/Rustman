//! Bounded declarative checks using RFC 6901 JSON Pointer, not a custom query language.
use crate::RequestId;
use serde::{Deserialize, Serialize};
pub mod numeric;
pub use numeric::{NumericCheck, NumericComparison};
pub const MAX_RULES: usize = 16;
pub const MAX_RULE_CONFIG_BYTES: usize = 64 * 1024;
#[derive(Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct StepRules {
    #[serde(default)]
    pub assertions: Vec<Assertion>,
    #[serde(default)]
    pub extractors: Vec<Extractor>,
}
impl std::fmt::Debug for StepRules {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StepRules")
            .field("assertions", &self.assertions.len())
            .field("extractors", &self.extractors.len())
            .finish()
    }
}
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Assertion {
    WebsocketEcho,
    MqttPublish,
    MqttRoundTrip,
    Status {
        code: u16,
    },
    Exists {
        pointer: String,
    },
    Equals {
        pointer: String,
        value: serde_json::Value,
    },
    Number {
        pointer: String,
        check: NumericCheck,
    },
    Text {
        pointer: Option<String>,
        comparison: TextComparison,
        value: String,
    },
    Bytes {
        value: Vec<u8>,
        offset: Option<u32>,
    },
    EqualsVariable {
        pointer: String,
        variable: String,
        value_type: ScalarType,
    },
}
#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TextComparison {
    Equals,
    Contains,
    StartsWith,
    EndsWith,
}
#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ScalarType {
    String,
    Number,
    Boolean,
}
impl Assertion {
    pub fn requires_body(&self) -> bool {
        !matches!(
            self,
            Self::Status { .. } | Self::WebsocketEcho | Self::MqttPublish | Self::MqttRoundTrip
        )
    }
    pub fn requires_json(&self) -> bool {
        matches!(
            self,
            Self::Exists { .. }
                | Self::Equals { .. }
                | Self::Number { .. }
                | Self::EqualsVariable { .. }
                | Self::Text {
                    pointer: Some(_),
                    ..
                }
        )
    }
}
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Extractor {
    pub pointer: String,
    pub variable: String,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RequestRules {
    pub request_id: RequestId,
    pub rules: StepRules,
}
impl StepRules {
    pub fn is_empty(&self) -> bool {
        self.assertions.is_empty() && self.extractors.is_empty()
    }
    pub fn validate(&self) -> Result<(), String> {
        if self.assertions.len() > MAX_RULES || self.extractors.len() > MAX_RULES {
            return Err("At most 16 assertions and 16 extractors per request".into());
        }
        if serde_json::to_vec(self)
            .map_err(|_| "Invalid rule configuration")?
            .len()
            > MAX_RULE_CONFIG_BYTES
        {
            return Err("Rule configuration exceeds 64 KiB".into());
        }
        for assertion in &self.assertions {
            match assertion {
                Assertion::Status { code } if *code > 599 => {
                    return Err("Invalid status assertion".into())
                }
                Assertion::Exists { pointer } | Assertion::Equals { pointer, .. } => {
                    validate_pointer(pointer)?
                }
                Assertion::Number { pointer, check } => {
                    validate_pointer(pointer)?;
                    check.validate()?;
                }
                Assertion::Text { pointer: Some(pointer), .. } => {
                    validate_pointer(pointer)?;
                }
                Assertion::Bytes { value, offset }
                    if value.len() > 16 * 1024 || offset.is_some_and(|v| v > 1024 * 1024) => {
                        return Err(
                            "Byte assertions allow at most 16 KiB at an offset below 1 MiB".into(),
                        );
                }
                Assertion::EqualsVariable {
                    pointer, variable, ..
                } => {
                    validate_pointer(pointer)?;
                    crate::scenario::validate_variable_name(variable)?;
                }
                _ => {}
            }
        }
        let mut names = std::collections::HashSet::new();
        for extractor in &self.extractors {
            validate_pointer(&extractor.pointer)?;
            let key = &extractor.variable;
            if key.is_empty()
                || key.len() > 128
                || !key.bytes().enumerate().all(|(i, b)| {
                    b == b'_' || b.is_ascii_alphabetic() || (i > 0 && b.is_ascii_digit())
                })
                || !names.insert(key)
            {
                return Err(
                    "Extractor variables must be unique identifiers, at most 128 ASCII characters"
                        .into(),
                );
            }
        }
        Ok(())
    }
}
fn validate_pointer(pointer: &str) -> Result<(), String> {
    if pointer.len() > 512 || (!pointer.is_empty() && !pointer.starts_with('/')) {
        return Err("Use an RFC 6901 JSON Pointer, at most 512 bytes".into());
    }
    let mut chars = pointer.chars();
    while let Some(ch) = chars.next() {
        if ch == '~' && !matches!(chars.next(), Some('0' | '1')) {
            return Err("JSON Pointer escapes must be ~0 or ~1".into());
        }
    }
    Ok(())
}
