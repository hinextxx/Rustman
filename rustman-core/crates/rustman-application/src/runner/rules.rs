//! Values stay inside one step/run. Only fixed rule outcomes cross the report boundary.
use super::{StepCompletion, StepStatus};
use rustman_domain::runner_rules::{Assertion, ScalarType, StepRules, TextComparison};
use serde::{Deserialize, Serialize};
const MAX_INSPECTION_BYTES: usize = 1024 * 1024;
pub const MAX_EXTRACTED_BYTES: usize = 64 * 1024;
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum RuleKind {
    Assertion,
    Extraction,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum RuleOutcome {
    Passed,
    Missing,
    Mismatch,
    TypeMismatch,
    InvalidJson,
    LimitExceeded,
    PrecisionLoss,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RuleResult {
    pub kind: RuleKind,
    pub index: u16,
    pub outcome: RuleOutcome,
}

pub(super) fn apply(result: &mut StepCompletion, body: &str, rules: &StepRules) {
    apply_bytes(result, body.as_bytes(), rules);
}

pub(super) fn apply_bytes(result: &mut StepCompletion, body: &[u8], rules: &StepRules) {
    if rules.is_empty() || result.status != StepStatus::Passed {
        return;
    }
    if rules.validate().is_err() {
        result.status = StepStatus::Failed;
        result.detail = "Invalid workflow rules";
        return;
    }
    let needs_json = !rules.extractors.is_empty()
        || rules
            .assertions
            .iter()
            .any(Assertion::requires_json);
    let json: Result<serde_json::Value, RuleOutcome> = if !needs_json {
        Ok(serde_json::Value::Null)
    } else if body.len() > MAX_INSPECTION_BYTES {
        Err(RuleOutcome::LimitExceeded)
    } else {
        serde_json::from_slice(body).map_err(|_| RuleOutcome::InvalidJson)
    };
    let lookup = |pointer: &str| {
        json.as_ref()
            .map_err(|e| *e)?
            .pointer(pointer)
            .ok_or(RuleOutcome::Missing)
    };
    for (index, assertion) in rules.assertions.iter().enumerate() {
        let outcome = if assertion.requires_body() && body.len() > MAX_INSPECTION_BYTES {
            RuleOutcome::LimitExceeded
        } else { match assertion {
            Assertion::MqttPublish | Assertion::MqttRoundTrip => {
                if result.protocol == super::RunProtocol::Mqtt { RuleOutcome::Passed }
                else { RuleOutcome::Mismatch }
            }
            Assertion::WebsocketEcho => {
                if result.protocol == super::RunProtocol::WebSocket {
                    RuleOutcome::Passed
                } else {
                    RuleOutcome::Mismatch
                }
            }
            Assertion::Status { code } => {
                if result
                    .http_status
                    .map(u32::from)
                    .or(result.grpc_status.map(|c| c as u32))
                    == Some(u32::from(*code))
                {
                    RuleOutcome::Passed
                } else {
                    RuleOutcome::Mismatch
                }
            }
            Assertion::Exists { pointer } => lookup(pointer)
                .map(|_| RuleOutcome::Passed)
                .unwrap_or_else(|e| e),
            Assertion::Equals { pointer, value } => lookup(pointer)
                .map(|actual| {
                    if actual == value {
                        RuleOutcome::Passed
                    } else {
                        RuleOutcome::Mismatch
                    }
                })
                .unwrap_or_else(|e| e),
            Assertion::Number { pointer, check } => lookup(pointer)
                .and_then(|value| value.as_number().ok_or(RuleOutcome::TypeMismatch))
                .and_then(|value| check.evaluate(value).ok_or(RuleOutcome::PrecisionLoss))
                .map(checked).unwrap_or_else(|e| e),
            Assertion::Text { pointer, comparison, value } => {
                let actual = if let Some(pointer) = pointer {
                    lookup(pointer).and_then(|v| v.as_str().ok_or(RuleOutcome::TypeMismatch))
                } else { std::str::from_utf8(body).map_err(|_| RuleOutcome::TypeMismatch) };
                actual.map(|actual| checked(match comparison {
                    TextComparison::Equals => actual == value,
                    TextComparison::Contains => actual.contains(value),
                    TextComparison::StartsWith => actual.starts_with(value),
                    TextComparison::EndsWith => actual.ends_with(value),
                })).unwrap_or_else(|e| e)
            }
            Assertion::Bytes { value, offset } => checked(match offset {
                None => body == value,
                Some(offset) => body.get(*offset as usize..).and_then(|v| v.get(..value.len())) == Some(value.as_slice()),
            }),
            // Variable assertions must be resolved before any protocol traffic.
            Assertion::EqualsVariable { .. } => RuleOutcome::Missing,
        }};
        if outcome == RuleOutcome::Passed {
            result.passed_tests += 1;
        } else {
            result.failed_tests += 1;
        }
        result.rules.push(RuleResult {
            kind: RuleKind::Assertion,
            index: index as u16,
            outcome,
        });
    }
    let mut extracted = Vec::new();
    let mut bytes = 0;
    for (index, extractor) in rules.extractors.iter().enumerate() {
        let value = lookup(&extractor.pointer)
            .and_then(|value| match value {
                serde_json::Value::String(v) => Ok(v.clone()),
                serde_json::Value::Bool(_) | serde_json::Value::Number(_) => Ok(value.to_string()),
                _ => Err(RuleOutcome::TypeMismatch),
            })
            .and_then(|value| {
                bytes += value.len() + extractor.variable.len();
                if value.len() > 16 * 1024 || bytes > MAX_EXTRACTED_BYTES {
                    Err(RuleOutcome::LimitExceeded)
                } else {
                    Ok(value)
                }
            });
        let outcome = match value {
            Ok(value) => {
                extracted.push((extractor.variable.clone(), value));
                RuleOutcome::Passed
            }
            Err(e) => e,
        };
        result.rules.push(RuleResult {
            kind: RuleKind::Extraction,
            index: index as u16,
            outcome,
        });
    }
    if result
        .rules
        .iter()
        .any(|r| r.outcome != RuleOutcome::Passed)
    {
        result.status = StepStatus::Failed;
        result.detail = "Workflow assertion or extraction failed";
    } else {
        result.extracted = extracted;
        result.detail = "Protocol and workflow rules passed";
    }
}

fn checked(passed: bool) -> RuleOutcome {
    if passed { RuleOutcome::Passed } else { RuleOutcome::Mismatch }
}

pub(super) fn resolve_variables(
    request: &super::RunRequest,
    environment: &Option<crate::catalog::Versioned<rustman_domain::catalog::Environment>>,
) -> Result<super::RunRequest, &'static str> {
    let mut request = request.clone();
    for assertion in &mut request.rules.assertions {
        if let Assertion::EqualsVariable { pointer, variable, value_type } = assertion {
            let raw = environment.as_ref().and_then(|e| e.value.entries.iter()
                .find(|e| e.enabled && e.key.trim() == variable)).map(|e| e.value.as_str())
                .ok_or("Assertion variable has no run-local value")?;
            if raw.len() > 16 * 1024 { return Err("Assertion variable exceeds 16 KiB"); }
            let value = match value_type {
                ScalarType::String => serde_json::Value::String(raw.into()),
                ScalarType::Number => serde_json::Value::Number(serde_json::from_str(raw)
                    .map_err(|_| "Assertion variable is not a JSON number")?),
                ScalarType::Boolean => serde_json::Value::Bool(serde_json::from_str(raw)
                    .map_err(|_| "Assertion variable is not a JSON boolean")?),
            };
            *assertion = Assertion::Equals { pointer: pointer.clone(), value };
        }
    }
    request.rules.validate().map_err(|_| "Resolved assertion rules exceed limits")?;
    Ok(request)
}

pub(super) fn merge_extracted(
    environment: &mut Option<crate::catalog::Versioned<rustman_domain::catalog::Environment>>,
    workspace: rustman_domain::WorkspaceId,
    values: Vec<(String, String)>,
    retained: &mut std::collections::BTreeMap<String, String>,
) -> Result<(), ()> {
    if values.is_empty() {
        return Ok(());
    }
    let mut next = retained.clone();
    next.extend(values.iter().cloned());
    if next.len() > 128
        || next.iter().map(|(k, v)| k.len() + v.len()).sum::<usize>() > MAX_EXTRACTED_BYTES
    {
        return Err(());
    }
    let mut current = environment
        .clone()
        .unwrap_or_else(|| crate::catalog::Versioned {
            revision: crate::records::RecordRevision::try_from(1)
                .expect("valid synthetic revision"),
            value: rustman_domain::catalog::Environment {
                id: rustman_domain::EnvironmentId::new(),
                workspace_id: workspace,
                name: "Run-local variables".into(),
                entries: vec![],
            },
        });
    for (key, value) in values {
        current.value.entries.retain(|e| e.key != key);
        current
            .value
            .entries
            .push(rustman_domain::catalog::EnvironmentEntry {
                id: rustman_domain::EnvironmentEntryId::new(),
                key,
                value,
                enabled: true,
            });
    }
    if current.value.validate().is_err() {
        return Err(());
    }
    *environment = Some(current);
    *retained = next;
    Ok(())
}
