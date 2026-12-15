use super::{
    parse_node_id, timeout, BTreeMap, DataValue, NodeId, OpcUaClient,
    OperationRequest, OperationResponse, ReadValueId, Result, RuntimeError, TimestampsToReturn,
};
use opcua::types::{BrowseDescription, BrowseDirection, StatusCode};

const MAX_NODES: usize = 64;

fn nodes(request: &OperationRequest) -> Result<Vec<NodeId>> {
    let targets = match request.options.get("nodes") {
        None => vec![request.target.as_str()],
        Some(DataValue::List(values)) if !values.is_empty() && values.len() <= MAX_NODES => values
            .iter()
            .map(|value| {
                if let DataValue::Text(value) = value {
                    Ok(value.as_str())
                } else {
                    Err(RuntimeError::Operation(
                        "OPC UA nodes must be text node IDs".into(),
                    ))
                }
            })
            .collect::<Result<Vec<_>>>()?,
        _ => {
            return Err(RuntimeError::Operation(
                "OPC UA operations accept 1-64 node IDs".into(),
            ))
        }
    };
    targets
        .into_iter()
        .map(|value| {
            if value.len() > 512 {
                return Err(RuntimeError::Operation(
                    "OPC UA node ID exceeds 512 bytes".into(),
                ));
            }
            parse_node_id(value)
        })
        .collect()
}

fn result(value: DataValue) -> OperationResponse {
    OperationResponse {
        value,
        diagnostics: Vec::new(),
    }
}

pub(super) fn sample(node: &NodeId, value: opcua::types::DataValue) -> DataValue {
    let status = value.status.unwrap_or(StatusCode::Good);
    let preview = crate::inspection::inspect(value.value.unwrap_or_default());
    let mut payload = preview.value;
    let truncated = preview.limited || !within_budget(&payload, &mut (64 * 1024), 0);
    if truncated { payload = DataValue::Text("Value exceeds the inspection limit".into()); }
    let data_type = preview.data_type;
    DataValue::Object(BTreeMap::from([
        ("node_id".into(), DataValue::Text(node.to_string())),
        ("status".into(), DataValue::Text(status.to_string())),
        ("good".into(), DataValue::Boolean(status.is_good())),
        ("truncated".into(), DataValue::Boolean(truncated)),
        ("data_type".into(), DataValue::Text(data_type)),
        (
            "source_timestamp".into(),
            value
                .source_timestamp
                .map_or(DataValue::Null, |time| DataValue::Text(time.to_string())),
        ),
        (
            "server_timestamp".into(),
            value
                .server_timestamp
                .map_or(DataValue::Null, |time| DataValue::Text(time.to_string())),
        ),
        ("value".into(), payload),
        ("unsupported".into(), DataValue::Boolean(preview.unsupported)),
        ("dimensions".into(), DataValue::List(preview.dimensions.into_iter().map(|v| DataValue::Unsigned(u64::from(v))).collect())),
    ]))
}

fn within_budget(value: &DataValue, budget: &mut usize, depth: usize) -> bool {
    if depth > 32 {
        return false;
    }
    let bytes = match value {
        DataValue::Text(value) => value.len(),
        DataValue::Bytes(value) => value.len(),
        _ => 16,
    };
    let Some(remaining) = budget.checked_sub(bytes) else {
        return false;
    };
    *budget = remaining;
    match value {
        DataValue::List(values) => values.iter().all(|v| within_budget(v, budget, depth + 1)),
        DataValue::Object(values) => values.iter().all(|(key, v)| {
            if let Some(left) = budget.checked_sub(key.len()) {
                *budget = left;
                within_budget(v, budget, depth + 1)
            } else {
                false
            }
        }),
        _ => true,
    }
}

impl OpcUaClient {
    pub(super) async fn read_set(&self, request: &OperationRequest) -> Result<OperationResponse> {
        if matches!(
            request.options.get("subscription"),
            Some(DataValue::Boolean(true))
        ) {
            return self.monitored_values(request);
        }
        let ids = nodes(request)?;
        let values = ids
            .iter()
            .cloned()
            .map(ReadValueId::from)
            .collect::<Vec<_>>();
        let samples = timeout(
            self.timeout,
            self.session.read(&values, TimestampsToReturn::Both, 0.0),
        )
        .await
        .map_err(|_| RuntimeError::Timeout)?
        .map_err(|e| RuntimeError::Operation(e.to_string()))?;
        if samples.len() != ids.len() {
            return Err(RuntimeError::Operation(
                "OPC UA returned an unexpected read count".into(),
            ));
        }
        Ok(result(DataValue::List(
            ids.iter()
                .zip(samples)
                .map(|(node, value)| sample(node, value))
                .collect(),
        )))
    }

    pub(super) async fn discover(
        &mut self,
        request: &OperationRequest,
    ) -> Result<OperationResponse> {
        if matches!(
            request.options.get("endpoints"),
            Some(DataValue::Boolean(true))
        ) {
            return Ok(result(DataValue::List(
                self.endpoints
                    .iter()
                    .map(|endpoint| {
                        DataValue::Object(BTreeMap::from([
                            (
                                "url".into(),
                                DataValue::Text(endpoint.endpoint_url.to_string()),
                            ),
                            (
                                "security_policy".into(),
                                DataValue::Text(endpoint.security_policy_uri.to_string()),
                            ),
                            (
                                "security_mode".into(),
                                DataValue::Text(format!("{:?}", endpoint.security_mode)),
                            ),
                            (
                                "security_level".into(),
                                DataValue::Unsigned(u64::from(endpoint.security_level)),
                            ),
                        ]))
                    })
                    .collect(),
            )));
        }
        let node_id = if request.target.trim().is_empty() {
            NodeId::from(84_u32)
        } else {
            parse_node_id(&request.target)?
        };
        let description = BrowseDescription {
            node_id,
            browse_direction: BrowseDirection::Forward,
            include_subtypes: true,
            result_mask: 63,
            ..Default::default()
        };
        let continuation = request.options.get("continue") == Some(&DataValue::Boolean(true));
        let results = if continuation {
            let (parent, token) = self.browse_cursor.take().ok_or_else(|| {
                RuntimeError::Operation("No browse continuation is active".into())
            })?;
            if parent != request.target {
                let _ = timeout(self.timeout, self.session.browse_next(true, &[token])).await;
                return Err(RuntimeError::Operation(
                    "Browse continuation belongs to another parent".into(),
                ));
            }
            timeout(self.timeout, self.session.browse_next(false, &[token])).await
        } else {
            if let Some((_, token)) = self.browse_cursor.take() {
                timeout(self.timeout, self.session.browse_next(true, &[token]))
                    .await
                    .map_err(|_| RuntimeError::Timeout)?
                    .map_err(|e| RuntimeError::Operation(e.to_string()))?;
            }
            timeout(self.timeout, self.session.browse(&[description], 256, None)).await
        }
        .map_err(|_| RuntimeError::Timeout)?
        .map_err(|e| RuntimeError::Operation(e.to_string()))?;
        let mut rows = Vec::new();
        let mut truncated = false;
        for browse in results {
            if browse.status_code.is_bad() {
                return Err(RuntimeError::Operation(format!(
                    "Browse failed: {}",
                    browse.status_code
                )));
            }
            if !browse.continuation_point.is_null() && !browse.continuation_point.is_empty() {
                truncated = true;
                self.browse_cursor = Some((request.target.clone(), browse.continuation_point));
            }
            let references = browse.references.unwrap_or_default();
            truncated |= references.len() > 256;
            rows.extend(references.iter().take(256).map(browse_reference));
        }
        Ok(result(DataValue::Object(BTreeMap::from([
            ("references".into(), DataValue::List(rows)),
            ("truncated".into(), DataValue::Boolean(truncated)),
        ]))))
    }
}

fn browse_reference(reference: &opcua::types::ReferenceDescription) -> DataValue {
    let local = reference.node_id.server_index == 0
        && (reference.node_id.namespace_uri.is_null()
            || reference.node_id.namespace_uri.is_empty());
    DataValue::Object(BTreeMap::from([
        (
            "node_id".into(),
            DataValue::Text(if local {
                reference.node_id.node_id.to_string()
            } else {
                reference.node_id.to_string()
            }),
        ),
        (
            "expanded_node_id".into(),
            DataValue::Text(reference.node_id.to_string()),
        ),
        ("local".into(), DataValue::Boolean(local)),
        (
            "browse_name".into(),
            DataValue::Text(reference.browse_name.name.to_string()),
        ),
        (
            "display_name".into(),
            DataValue::Text(reference.display_name.text.to_string()),
        ),
        (
            "node_class".into(),
            DataValue::Text(format!("{:?}", reference.node_class)),
        ),
    ]))
}
