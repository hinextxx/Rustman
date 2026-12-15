//! Exact response eligibility; candidates are evaluated in their route-list order.
use crate::{HttpHeaderConfig, SimulatorError};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HttpConditions {
    #[serde(default)]
    pub query: Vec<HttpHeaderConfig>,
    #[serde(default)]
    pub headers: Vec<HttpHeaderConfig>,
}
impl HttpConditions {
    pub fn validate(&self) -> Result<(), SimulatorError> {
        for (rows, header) in [(&self.query, false), (&self.headers, true)] {
            let mut names = std::collections::BTreeSet::new();
            if rows.len() > 16 { return Err(invalid("HTTP conditions support at most 16 query and 16 header predicates")); }
            for row in rows {
                if row.name.is_empty() || row.name.len() > 128 || row.value.len() > 1024
                    || row.name.chars().any(char::is_control) || row.value.chars().any(char::is_control) {
                    return Err(invalid("Invalid bounded HTTP condition name or value"));
                }
                if row.enabled && !names.insert(if header {row.name.to_ascii_lowercase()} else {row.name.clone()}) {
                    return Err(invalid("An HTTP condition cannot repeat the same query/header name"));
                }
            }
        }
        Ok(())
    }
    pub fn unconditional(&self) -> bool {
        !self.query.iter().chain(&self.headers).any(|r| r.enabled)
    }
    pub fn canonical(&self) -> Vec<(bool, String, String)> {
        let mut rows = self.query.iter().filter(|r| r.enabled).map(|r| (false,r.name.clone(),r.value.clone()))
            .chain(self.headers.iter().filter(|r| r.enabled).map(|r| (true,r.name.to_ascii_lowercase(),r.value.clone()))).collect::<Vec<_>>();
        rows.sort(); rows
    }
}
fn invalid(message:&str) -> SimulatorError { SimulatorError::InvalidConfiguration(message.into()) }
