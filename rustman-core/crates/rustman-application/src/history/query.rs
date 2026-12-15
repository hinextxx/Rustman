//! History browsing reads bounded scalar views, never full saved input documents.
use super::HistoryRepository;
use crate::{
    documents::StorageError,
    records::{RecordRevision, SummaryCursor, SummaryQuery},
};
use rustman_domain::ExecutionId;

pub const HISTORY_PAGE_SIZE: u16 = 32;
pub const HISTORY_PROTOCOLS: &[&str] = &[
    "http",
    "websocket",
    "graphql",
    "sse",
    "socket_io",
    "mqtt",
    "tcp",
    "udp",
    "serial",
    "industrial",
    "coap",
    "grpc",
];

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HistoryFilter {
    pub search: String,
    pub protocol: Option<String>,
    pub starred_only: bool,
}

#[derive(Clone, Debug)]
pub struct HistorySummary {
    pub id: ExecutionId,
    pub revision: RecordRevision,
    pub created_at_ms: i64,
    pub name: String,
    pub protocol: String,
    pub method: String,
    pub endpoint: String,
    pub status: Option<String>,
    pub duration: Option<String>,
    pub starred: bool,
}

#[derive(Clone, Debug, Default)]
pub struct HistoryPage {
    pub items: Vec<HistorySummary>,
    pub next: Option<SummaryCursor>,
    pub total: u64,
}

impl HistoryRepository {
    pub async fn summaries(
        &self,
        filter: &HistoryFilter,
        after: Option<SummaryCursor>,
    ) -> Result<HistoryPage, StorageError> {
        if filter.search.len() > 512
            || filter
                .protocol
                .as_deref()
                .is_some_and(|p| !HISTORY_PROTOCOLS.contains(&p))
        {
            return Err(StorageError::InvalidInput("Invalid history filter".into()));
        }
        let fields = [
            "$.version",
            "$.entry.workspace_id",
            "$.entry.id",
            "$.entry.request.name",
            "$.entry.request.protocol.type",
            "$.entry.starred",
            "$.entry.status_text",
            "$.entry.duration_text",
            "$.entry.request.protocol.input.method",
            "$.entry.request.protocol.input.url",
            "$.entry.request.protocol.input.address",
            "$.entry.request.protocol.input.port.device",
            "$.entry.request.protocol.input.endpoint",
            "$.entry.request.protocol.input.modbus.transport",
            "$.entry.request.protocol.input.modbus.host",
            "$.entry.request.protocol.input.modbus.serial.device",
            "$.entry.request.protocol.input.opc_ua.host",
            "$.entry.request.protocol.input.plc.host",
        ];
        let mut equals = Vec::new();
        if let Some(protocol) = &filter.protocol {
            equals.push((fields[4].into(), protocol.clone()));
        }
        if filter.starred_only {
            equals.push((fields[5].into(), "1".into()));
        }
        let page = self
            .store
            .summaries(&SummaryQuery {
                namespace: self.namespace(),
                fields: fields.iter().map(|s| (*s).into()).collect(),
                order_field: "$.entry.created_at_ms".into(),
                search_fields: [3, 9, 10, 11, 12, 14, 15, 16, 17]
                    .map(|i| fields[i].into())
                    .to_vec(),
                search: filter.search.trim().into(),
                equals,
                after,
                limit: HISTORY_PAGE_SIZE,
            })
            .await?;
        let mut items = Vec::with_capacity(page.records.len());
        for record in page.records {
            if record.fields.len() != fields.len() {
                return Err(StorageError::InvalidDocument);
            }
            let get = |index: usize| record.fields[index].as_deref();
            if get(0) != Some("1")
                || get(1) != Some(self.workspace.to_string().as_str())
                || get(2) != Some(record.key.as_str())
            {
                return Err(StorageError::InvalidDocument);
            }
            let required = |index| get(index).ok_or(StorageError::InvalidDocument);
            let protocol = required(4)?;
            if !HISTORY_PROTOCOLS.contains(&protocol) {
                return Err(StorageError::InvalidDocument);
            }
            let endpoint = match protocol {
                "tcp" | "udp" => required(10)?,
                "serial" => required(11)?,
                "grpc" => required(12)?,
                "industrial" => {
                    if get(13) == Some("rtu") {
                        required(15)?
                    } else {
                        get(14)
                            .or_else(|| get(16))
                            .or_else(|| get(17))
                            .ok_or(StorageError::InvalidDocument)?
                    }
                }
                _ => required(9)?,
            };
            let method = match protocol {
                "http" => required(8)?.into(),
                "websocket" => "WS".into(),
                "socket_io" => "SOCKET.IO".into(),
                _ => protocol.to_ascii_uppercase(),
            };
            let starred = match required(5)? {
                "1" => true,
                "0" => false,
                _ => return Err(StorageError::InvalidDocument),
            };
            items.push(HistorySummary {
                id: record
                    .key
                    .parse()
                    .map_err(|_| StorageError::InvalidDocument)?,
                revision: record.revision,
                created_at_ms: record.order,
                name: required(3)?.into(),
                protocol: protocol.into(),
                method,
                endpoint: endpoint.into(),
                status: get(6).map(str::to_owned),
                duration: get(7).map(str::to_owned),
                starred,
            });
        }
        Ok(HistoryPage {
            items,
            next: page.next,
            total: page.total,
        })
    }
}
