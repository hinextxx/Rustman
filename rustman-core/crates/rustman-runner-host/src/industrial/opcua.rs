//! OPC UA snapshots reuse the worker's acknowledged subscription and quality metadata.
use super::*;
use rustman_iot_api::{OpcUaMonitorGroup, OperationKind, OperationRequest, SessionId};
use std::collections::BTreeMap;
impl IndustrialBridge {
    pub(super) async fn opcua(
        &self,
        input: OpcUaDefinition,
        observations: Option<u16>,
        output: Option<tokio::sync::mpsc::Sender<Vec<u8>>>,
        cancel: CancellationToken,
    ) -> Result<Vec<u8>, ReadFailure> {
        input.validate().map_err(|_| ReadFailure::Invalid)?;
        if observations.is_some_and(|n| !(1..=100).contains(&n)) {
            return Err(ReadFailure::Invalid);
        }
        let mut owner = self.active.lock().await;
        if owner.is_some() {
            return Err(ReadFailure::Unavailable);
        }
        if cancel.is_cancelled() {
            return Err(ReadFailure::Canceled);
        }
        *owner = Some(
            ChildBackendClient::spawn(worker_path().ok_or(ReadFailure::Unavailable)?)
                .map_err(|_| ReadFailure::Unavailable)?,
        );
        let client = owner.as_mut().ok_or(ReadFailure::Unavailable)?;
        let mut endpoint = Endpoint::new(&input.host, input.port);
        endpoint
            .options
            .insert("path".into(), input.endpoint_path.clone());
        use rustman_application::domain::request::industrial::OpcUaSecurityMode;
        match input.security.mode {
            OpcUaSecurityMode::None => {
                endpoint.options.insert("security_policy".into(), "None".into());
                endpoint.options.insert("security_mode".into(), "None".into());
            }
            OpcUaSecurityMode::Basic256Sha256SignAndEncrypt => {
                endpoint.options.extend([
                    ("security_policy".into(), "Basic256Sha256".into()),
                    ("security_mode".into(), "SignAndEncrypt".into()),
                    ("pki_dir".into(), input.security.pki_dir.clone()),
                    ("certificate_path".into(), input.security.certificate_path.clone()),
                    ("private_key_path".into(), input.security.private_key_path.clone()),
                ]);
            }
        }
        let exchange = async {
            let BackendResult::Connected { session_id } = client
                .request(BackendCommand::Connect {
                    protocol: ProtocolId::OpcUa,
                    options: ConnectionOptions::new(
                        endpoint,
                        Duration::from_millis(input.timeout_ms),
                    ),
                })
                .await
                .map_err(map_error)?
            else {
                return Err(ReadFailure::Transport);
            };
            let body = if let Some(count) = observations {
                let group = OpcUaMonitorGroup {
                    name: "scenario".into(),
                    nodes: input.nodes.clone(),
                    publishing_ms: input.publishing_ms,
                    sampling_ms: input.publishing_ms,
                    queue_size: 1,
                    ..Default::default()
                };
                group.validate().map_err(|_| ReadFailure::Invalid)?;
                let created =
                    execute(client, &session_id, group.request(OperationKind::Subscribe)).await?;
                let DataValue::Object(created) = created else {
                    return Err(ReadFailure::Transport);
                };
                let Some(DataValue::List(items)) = created.get("items") else {
                    return Err(ReadFailure::Transport);
                };
                if items.len()!=input.nodes.len() || items.iter().any(|v|!matches!(v,DataValue::Object(v) if v.get("good")==Some(&DataValue::Boolean(true)))) {return Err(ReadFailure::Transport)}
                let mut last = vec![0; input.nodes.len()];
                let mut received = 0;
                let mut bytes = 0usize;
                for _ in 0..3000 {
                    let mut request = group.request(OperationKind::Read);
                    request
                        .options
                        .insert("subscription".into(), DataValue::Boolean(true));
                    let value = execute(client, &session_id, request).await?;
                    let json = plain(&value)?;
                    let rows = json.as_array().ok_or(ReadFailure::Transport)?;
                    if rows.len() != input.nodes.len() {
                        return Err(ReadFailure::Transport);
                    }
                    let mut current = Vec::new();
                    let mut timestamps = Vec::new();
                    let mut ready = true;
                    for node in &input.nodes {
                        let row = rows
                            .iter()
                            .find(|r| {
                                r.get("node_id").and_then(serde_json::Value::as_str) == Some(node)
                            })
                            .ok_or(ReadFailure::Transport)?;
                        if row.get("good") != Some(&true.into()) {
                            return Err(ReadFailure::Transport);
                        }
                        let stamp = row
                            .get("received_unix_ms")
                            .and_then(serde_json::Value::as_u64)
                            .unwrap_or(0);
                        ready &= stamp > 0;
                        if stamp > 0 && row.get("truncated") != Some(&false.into()) {
                            return Err(ReadFailure::Invalid);
                        }
                        timestamps.push(stamp);
                        current.push(row.clone());
                    }
                    if ready && timestamps != last {
                        last = timestamps;
                        let body = serde_json::to_vec(&serde_json::json!({"values":current}))
                            .map_err(|_| ReadFailure::Invalid)?;
                        bytes = bytes.saturating_add(body.len());
                        if bytes > 1024 * 1024 {
                            return Err(ReadFailure::Invalid);
                        }
                        output
                            .as_ref()
                            .ok_or(ReadFailure::Invalid)?
                            .send(body)
                            .await
                            .map_err(|_| ReadFailure::Canceled)?;
                        received += 1;
                        if received == count {
                            break;
                        }
                    }
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
                if received != count {
                    return Err(ReadFailure::TimedOut);
                }
                execute(
                    client,
                    &session_id,
                    group.request(OperationKind::Unsubscribe),
                )
                .await?;
                Vec::new()
            } else {
                let request = OperationRequest {
                    operation: OperationKind::Read,
                    target: String::new(),
                    quantity: None,
                    value: None,
                    options: BTreeMap::from([(
                        "nodes".into(),
                        DataValue::List(input.nodes.iter().cloned().map(DataValue::Text).collect()),
                    )]),
                };
                let value = execute(client, &session_id, request).await?;
                let json = plain(&value)?;
                let rows = json.as_array().ok_or(ReadFailure::Transport)?;
                if rows.len() != input.nodes.len()
                    || rows.iter().any(|r| {
                        r.get("good") != Some(&true.into())
                            || r.get("truncated") != Some(&false.into())
                    })
                {
                    return Err(ReadFailure::Invalid);
                }
                serde_json::to_vec(&serde_json::json!({"values":json}))
                    .map_err(|_| ReadFailure::Invalid)?
            };
            if !matches!(
                client
                    .request(BackendCommand::Disconnect { session_id })
                    .await
                    .map_err(map_error)?,
                BackendResult::Disconnected
            ) {
                return Err(ReadFailure::Transport);
            }
            Ok(body)
        };
        tokio::select! {biased; ()=cancel.cancelled()=>Err(ReadFailure::Canceled),result=tokio::time::timeout(Duration::from_millis(input.timeout_ms),exchange)=>result.unwrap_or(Err(ReadFailure::TimedOut))}
    }
}
async fn execute(
    client: &mut ChildBackendClient,
    session_id: &SessionId,
    request: OperationRequest,
) -> Result<DataValue, ReadFailure> {
    let BackendResult::Operation(response) = client
        .request(BackendCommand::Execute {
            session_id: session_id.clone(),
            request,
        })
        .await
        .map_err(map_error)?
    else {
        return Err(ReadFailure::Transport);
    };
    Ok(response.value)
}
