//! Bounded scalar projections; JSON paths are a restricted member-only grammar, not SQL.
use serde::{Deserialize, Serialize};

pub const MAX_SUMMARY_BYTES: usize = 256 * 1024;
pub const MAX_FIELD_BYTES: usize = 16 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SummaryCursor {
    pub order: i64,
    pub key: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SummaryQuery {
    pub namespace: String,
    pub fields: Vec<String>,
    pub order_field: String,
    pub search_fields: Vec<String>,
    pub search: String,
    pub equals: Vec<(String, String)>,
    pub after: Option<SummaryCursor>,
    pub limit: u16,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecordSummary {
    pub key: String,
    pub revision: u64,
    pub order: i64,
    pub fields: Vec<Option<String>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SummaryPage {
    pub records: Vec<RecordSummary>,
    pub next: Option<SummaryCursor>,
    pub total: u64,
}

impl SummaryQuery {
    pub fn is_valid(&self) -> bool {
        let path = |s: &str| {
            s.len() <= 256
                && s.strip_prefix("$.").is_some_and(|s| {
                    s.split('.').all(|part| {
                        !part.is_empty()
                            && part.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
                    })
                })
        };
        !self.namespace.trim().is_empty()
            && self.namespace.len() <= 512
            && (1..=64).contains(&self.limit)
            && !self.fields.is_empty()
            && self.fields.len() <= 24
            && self.fields.iter().all(|s| path(s))
            && path(&self.order_field)
            && self.search_fields.len() <= 16
            && self.search_fields.iter().all(|s| path(s))
            && self.search.len() <= 512
            && (self.search.is_empty() || !self.search_fields.is_empty())
            && self.equals.len() <= 8
            && self.equals.iter().all(|(s, v)| path(s) && v.len() <= 512)
            && self
                .after
                .as_ref()
                .is_none_or(|c| !c.key.trim().is_empty() && c.key.len() <= 512)
    }

    pub fn accepts_page(&self, page: &SummaryPage) -> bool {
        self.is_valid()
            && page.records.len() <= usize::from(self.limit)
            && page.total >= page.records.len() as u64
            && page.records.iter().enumerate().all(|(i, r)| {
                !r.key.trim().is_empty()
                    && r.key.len() <= 512
                    && r.revision > 0
                    && r.revision <= super::MAX_REVISION
                    && r.fields.len() == self.fields.len()
                    && r.fields
                        .iter()
                        .flatten()
                        .all(|f| f.len() <= MAX_FIELD_BYTES)
                    && self
                        .after
                        .as_ref()
                        .is_none_or(|c| (r.order, &r.key) < (c.order, &c.key))
                    && (i == 0
                        || (r.order, &r.key)
                            < (page.records[i - 1].order, &page.records[i - 1].key))
            })
            && page
                .records
                .iter()
                .flat_map(|r| &r.fields)
                .flatten()
                .map(String::len)
                .sum::<usize>()
                <= MAX_SUMMARY_BYTES
            && page.next.as_ref().is_none_or(|c| {
                page.records
                    .last()
                    .is_some_and(|r| r.order == c.order && r.key == c.key)
            })
    }
}
