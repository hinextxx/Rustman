//! Scalar-only record views keep large request bodies out of routine projections.
use super::RecordRevision;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SummaryCursor {
    pub order: i64,
    pub key: String,
}

#[derive(Clone, Debug)]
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

#[derive(Clone, Debug)]
pub struct RecordSummary {
    pub key: String,
    pub revision: RecordRevision,
    pub order: i64,
    pub fields: Vec<Option<String>>,
}

#[derive(Clone, Debug)]
pub struct SummaryPage {
    pub records: Vec<RecordSummary>,
    pub next: Option<SummaryCursor>,
    pub total: u64,
}
