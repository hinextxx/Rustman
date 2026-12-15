//! Read scalar JSON members without transferring the stored documents to the desktop.
use rustman_storage_api::records::{
    MAX_FIELD_BYTES, MAX_SUMMARY_BYTES, RecordSummary, SummaryCursor, SummaryPage, SummaryQuery,
};
use std::fmt::Write as _;
use turso::Value;

use super::{StorageError, TursoDocumentStore};

impl TursoDocumentStore {
    /// Returns a descending integer/key page and the matching count from one transaction.
    ///
    /// # Errors
    /// Rejects unsafe paths, non-scalar fields, invalid ordering values and oversized rows.
    pub async fn summarize_records(
        &self,
        query: &SummaryQuery,
    ) -> Result<SummaryPage, StorageError> {
        if !query.is_valid() {
            return Err(StorageError::InvalidRecords);
        }
        let (mut filter, mut parameters) = summary_filter(query);
        let order = extract(&query.order_field);
        let mut connection = self.connection.lock().await;
        let transaction = connection.transaction().await?;
        let mut count = transaction
            .query(
                &format!("SELECT COUNT(*) FROM rustman_records WHERE {filter}"),
                parameters.clone(),
            )
            .await?;
        let count_row = count.next().await?.ok_or(StorageError::InvalidRecords)?;
        let total =
            u64::try_from(count_row.get::<i64>(0)?).map_err(|_| StorageError::InvalidRecords)?;
        drop(count);
        if let Some(cursor) = &query.after {
            parameters.push(Value::Integer(cursor.order));
            let order_param = parameters.len();
            parameters.push(Value::Text(cursor.key.clone()));
            write!(
                filter,
                " AND ({order} < ?{order_param} OR ({order} = ?{order_param} AND record_key < ?{}))",
                parameters.len()
            )
            .expect("writing to a String cannot fail");
        }
        let fields = summary_fields(query);
        parameters.push(Value::Integer(i64::from(query.limit) + 1));
        let mut rows = transaction.query(
            &format!("SELECT record_key, revision, ordered_at{fields} FROM (SELECT record_key, revision, record_value, {order} AS ordered_at FROM rustman_records WHERE {filter} ORDER BY {order} DESC, record_key COLLATE BINARY DESC LIMIT ?{}) AS page ORDER BY ordered_at DESC, record_key COLLATE BINARY DESC", parameters.len()),
            parameters,
        ).await?;
        let mut page = SummaryPage {
            records: Vec::new(),
            next: None,
            total,
        };
        let mut bytes = 0;
        while let Some(row) = rows.next().await? {
            if page.records.len() == usize::from(query.limit) {
                page.next = page.records.last().map(|r| SummaryCursor {
                    order: r.order,
                    key: r.key.clone(),
                });
                break;
            }
            let mut fields = Vec::with_capacity(query.fields.len());
            for index in 0..query.fields.len() {
                let column = index * 2 + 3;
                let kind = row.get::<Option<String>>(column + 1)?;
                if kind.as_deref().is_some_and(|kind| {
                    !matches!(
                        kind,
                        "null" | "text" | "integer" | "real" | "true" | "false"
                    )
                }) {
                    return Err(StorageError::InvalidRecords);
                }
                let value = row.get::<Option<String>>(column)?;
                if value.as_ref().is_some_and(|v| v.len() > MAX_FIELD_BYTES) {
                    return Err(StorageError::InvalidRecords);
                }
                fields.push(value);
            }
            let row_bytes = fields.iter().flatten().map(String::len).sum::<usize>();
            if bytes + row_bytes > MAX_SUMMARY_BYTES {
                page.next = page.records.last().map(|r| SummaryCursor {
                    order: r.order,
                    key: r.key.clone(),
                });
                if page.next.is_none() {
                    return Err(StorageError::InvalidRecords);
                }
                break;
            }
            bytes += row_bytes;
            page.records.push(RecordSummary {
                key: row.get::<String>(0)?,
                revision: u64::try_from(row.get::<i64>(1)?)
                    .map_err(|_| StorageError::InvalidRecords)?,
                order: row.get::<i64>(2)?,
                fields,
            });
        }
        drop(rows);
        if !query.accepts_page(&page) {
            return Err(StorageError::InvalidRecords);
        }
        transaction.commit().await?;
        Ok(page)
    }
}

// Paths have passed the member-only grammar. All user-provided values remain bound.
fn extract(path: &str) -> String {
    format!("json_extract(record_value, '{path}')")
}

fn summary_filter(query: &SummaryQuery) -> (String, Vec<Value>) {
    let mut filter = "namespace = ?1 AND record_value IS NOT NULL".to_string();
    let mut parameters = vec![Value::Text(query.namespace.clone())];
    for (path, value) in &query.equals {
        parameters.push(Value::Text(value.clone()));
        write!(
            filter,
            " AND CAST({} AS TEXT) = ?{}",
            extract(path),
            parameters.len()
        )
        .expect("writing to a String cannot fail");
    }
    if !query.search.is_empty() {
        parameters.push(Value::Text(query.search.to_ascii_lowercase()));
        filter.push_str(" AND (");
        for (index, path) in query.search_fields.iter().enumerate() {
            if index > 0 {
                filter.push_str(" OR ");
            }
            write!(
                filter,
                "instr(lower(COALESCE(CAST({} AS TEXT), '')), ?{}) > 0",
                extract(path),
                parameters.len()
            )
            .expect("writing to a String cannot fail");
        }
        filter.push(')');
    }
    (filter, parameters)
}

fn summary_fields(query: &SummaryQuery) -> String {
    let mut fields = String::new();
    for path in &query.fields {
        write!(
            fields,
            ", CAST({} AS TEXT), json_type(record_value, '{path}')",
            extract(path)
        )
        .expect("writing to a String cannot fail");
    }
    fields
}
