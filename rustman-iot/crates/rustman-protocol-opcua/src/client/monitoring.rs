use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use opcua::client::DataChangeCallback;
use opcua::types::{MonitoredItemCreateRequest, TimestampsToReturn};
use rustman_iot_api::{
    monitor_group_name, DataValue, OpcUaMonitorGroup, OperationRequest, OperationResponse,
    MAX_MONITOR_GROUPS,
};
use rustman_iot_runtime::{Result, RuntimeError};
use tokio::time::timeout;

use super::{advanced::sample, parse_node_id, OpcUaClient};

struct MonitoredPoint {
    client_handle: u32,
    remote_id: Option<u32>,
    creation: BTreeMap<String, DataValue>,
    latest: DataValue,
}

pub(super) struct MonitorGroup {
    remote_id: u32,
    settings: OpcUaMonitorGroup,
    aliases: BTreeMap<String, String>,
    points: Arc<Mutex<BTreeMap<String, MonitoredPoint>>>,
}

fn response(value: DataValue) -> OperationResponse {
    OperationResponse {
        value,
        diagnostics: Vec::new(),
    }
}

fn error(message: impl Into<String>) -> RuntimeError {
    RuntimeError::Operation(message.into())
}

impl OpcUaClient {
    pub(super) fn monitored_values(&self, request: &OperationRequest) -> Result<OperationResponse> {
        if self.groups.is_empty() {
            return Err(error("No OPC UA monitored subscription is active"));
        }
        let all = request.options.get("all_groups") == Some(&DataValue::Boolean(true));
        let name = monitor_group_name(request).map_err(error)?;
        let mut rows = Vec::new();
        for (group_name, group) in &self.groups {
            if all || *group_name == name {
                for (node, point) in group.points.lock().unwrap().iter() {
                    let mut row = point.creation.clone();
                    if let DataValue::Object(value) = &point.latest {
                        row.extend(value.clone());
                    }
                    row.insert("canonical_node_id".into(), DataValue::Text(node.clone()));
                    row.insert(
                        "node_id".into(),
                        DataValue::Text(group.aliases.get(node).unwrap_or(node).clone()),
                    );
                    row.insert("group".into(), DataValue::Text(group_name.clone()));
                    rows.push(DataValue::Object(row));
                }
            }
        }
        Ok(response(DataValue::List(rows)))
    }

    pub(super) async fn subscribe(
        &mut self,
        request: &OperationRequest,
    ) -> Result<OperationResponse> {
        let mut config = OpcUaMonitorGroup::from_request(request).map_err(error)?;
        let original_nodes = config.nodes.clone();
        // Canonical IDs prevent equivalent spellings from creating duplicate items.
        config.nodes = config
            .nodes
            .iter()
            .map(|n| parse_node_id(n).map(|n| n.to_string()))
            .collect::<Result<_>>()?;
        config.validate().map_err(error)?;
        if let Some(group) = self.groups.get(&config.name) {
            if group.settings.publishing_ms != config.publishing_ms
                || group.settings.sampling_ms != config.sampling_ms
                || group.settings.queue_size != config.queue_size
                || group.settings.discard_oldest != config.discard_oldest
                || group.settings.absolute_deadband != config.absolute_deadband
            {
                return Err(error(
                    "Stop this group before changing monitoring parameters",
                ));
            }
        } else {
            if self.groups.len() >= MAX_MONITOR_GROUPS {
                return Err(error("At most four monitoring groups may be active"));
            }
            let group = self.create_monitor_group(&config).await?;
            self.groups.insert(config.name.clone(), group);
        }
        self.groups
            .get_mut(&config.name)
            .expect("created group")
            .aliases = config.nodes.iter().cloned().zip(original_nodes).collect();
        let deadline = self.timeout;
        let result = timeout(deadline, self.update_monitored_points(&config))
            .await
            .unwrap_or(Err(RuntimeError::Timeout));
        if let Err(reason) = result {
            // An uncertain mutation cannot safely retain or replay remote handles.
            let _ = timeout(self.timeout, self.session.disconnect()).await;
            self.groups.clear();
            return Err(RuntimeError::Connection(format!(
                "Monitoring update failed; session closed, reconnect before retrying: {reason}"
            )));
        }
        let group = &self.groups[&config.name];
        let revised_ms = self
            .session
            .subscription_state()
            .lock()
            .get(group.remote_id)
            .map(|s| u64::try_from(s.publishing_interval().as_millis()).unwrap_or(u64::MAX));
        let mut read = config.request(rustman_iot_api::OperationKind::Read);
        read.options
            .insert("subscription".into(), DataValue::Boolean(true));
        let rows = self.monitored_values(&read)?.value;
        Ok(response(DataValue::Object(BTreeMap::from([
            ("group".into(), DataValue::Text(config.name)),
            (
                "subscription_id".into(),
                DataValue::Unsigned(u64::from(group.remote_id)),
            ),
            (
                "revised_publishing_ms".into(),
                revised_ms.map_or(DataValue::Null, DataValue::Unsigned),
            ),
            ("items".into(), rows),
        ]))))
    }

    async fn create_monitor_group(&mut self, config: &OpcUaMonitorGroup) -> Result<MonitorGroup> {
        let points = Arc::new(Mutex::new(BTreeMap::<String, MonitoredPoint>::new()));
        let values = points.clone();
        let remote_id = timeout(
            self.timeout,
            self.session.create_subscription(
                Duration::from_millis(config.publishing_ms),
                60,
                10,
                64,
                0,
                true,
                DataChangeCallback::new(move |value, item| {
                    let node = &item.item_to_monitor().node_id;
                    let mut points = values.lock().unwrap();
                    if let Some(point) = points.get_mut(&node.to_string()) {
                        // A removed/re-added node must reject its old notification stream.
                        if point.client_handle != item.client_handle() {
                            return;
                        }
                        let mut value = sample(node, value);
                        if let DataValue::Object(row) = &mut value {
                            let millis = SystemTime::now()
                                .duration_since(UNIX_EPOCH)
                                .unwrap_or_default()
                                .as_millis();
                            row.insert(
                                "received_unix_ms".into(),
                                DataValue::Unsigned(u64::try_from(millis).unwrap_or(u64::MAX)),
                            );
                        }
                        point.latest = value;
                    }
                }),
            ),
        )
        .await;
        let remote_id = match remote_id {
            Ok(Ok(id)) => id,
            result => {
                // A timed-out create may have succeeded remotely. Close, never retry it.
                let _ = timeout(self.timeout, self.session.disconnect()).await;
                self.groups.clear();
                return Err(RuntimeError::Connection(format!(
                    "Subscription creation failed; reconnect before retrying: {result:?}"
                )));
            }
        };
        Ok(MonitorGroup {
            remote_id,
            settings: config.clone(),
            aliases: BTreeMap::new(),
            points,
        })
    }

    async fn update_monitored_points(&mut self, config: &OpcUaMonitorGroup) -> Result<()> {
        let group = self.groups.get_mut(&config.name).expect("created group");
        remove_obsolete_points(&self.session, self.timeout, group, config).await?;
        let pending: Vec<_> = config
            .nodes
            .iter()
            .filter(|n| {
                group
                    .points
                    .lock()
                    .unwrap()
                    .get(*n)
                    .is_none_or(|p| p.remote_id.is_none())
            })
            .cloned()
            .collect();
        // Conservative one-item service calls work with small device operation limits.
        // Healthy items keep their server IDs; only new or failed items are created.
        for node in pending {
            let handle = self.next_monitor_handle;
            self.next_monitor_handle = handle
                .checked_add(1)
                .ok_or_else(|| error("Monitoring handle space exhausted; reconnect"))?;
            group.points.lock().unwrap().insert(
                node.clone(),
                MonitoredPoint {
                    client_handle: handle,
                    remote_id: None,
                    creation: BTreeMap::from([(
                        "status".into(),
                        DataValue::Text("Waiting for first value".into()),
                    )]),
                    latest: DataValue::Null,
                },
            );
            if !config.absolute_deadband.is_empty() {
                if let Some(message) =
                    validate_deadband_type(&self.session, self.timeout, &node).await?
                {
                    let mut points = group.points.lock().unwrap();
                    let point = points.get_mut(&node).expect("pending point");
                    point.creation = BTreeMap::from([
                        ("good".into(), DataValue::Boolean(false)),
                        ("status".into(), DataValue::Text(message.clone())),
                        ("creation_status".into(), DataValue::Text(message)),
                    ]);
                    continue;
                }
            }
            let item = monitoring_item(config, &node, handle)?;
            let created = timeout(
                self.timeout,
                self.session.create_monitored_items(
                    group.remote_id,
                    TimestampsToReturn::Both,
                    vec![item],
                ),
            )
            .await
            .map_err(|_| RuntimeError::Timeout)?
            .map_err(|e| error(e.to_string()))?;
            if created.len() != 1 {
                return Err(error("Unexpected monitored item result count"));
            }
            let result = &created[0].result;
            let mut points = group.points.lock().unwrap();
            let point = points.get_mut(&node).expect("pending point");
            point.remote_id = result
                .status_code
                .is_good()
                .then_some(result.monitored_item_id);
            point.creation = creation_metadata(result);
        }
        group.settings = config.clone();
        Ok(())
    }

    pub(super) async fn unsubscribe(
        &mut self,
        request: &OperationRequest,
    ) -> Result<OperationResponse> {
        let name = monitor_group_name(request).map_err(error)?;
        if let Some(group) = self.groups.get(&name) {
            let result = timeout(
                self.timeout,
                self.session.delete_subscriptions(&[group.remote_id]),
            )
            .await
            .map_err(|_| RuntimeError::Timeout)?
            .map_err(|e| error(e.to_string()))?;
            if result.len() != 1 || result[0].is_bad() {
                return Err(error("Subscription deletion was not confirmed"));
            }
            self.groups.remove(&name);
        }
        Ok(response(DataValue::Null))
    }
}

fn monitoring_item(
    config: &OpcUaMonitorGroup,
    node: &str,
    handle: u32,
) -> Result<MonitoredItemCreateRequest> {
    let mut item = MonitoredItemCreateRequest::from(parse_node_id(node)?);
    item.requested_parameters.client_handle = handle;
    item.requested_parameters.sampling_interval =
        f64::from(u32::try_from(config.sampling_ms).expect("validated sampling interval"));
    item.requested_parameters.queue_size = config.queue_size;
    item.requested_parameters.discard_oldest = config.discard_oldest;
    if !config.absolute_deadband.is_empty() {
        item.requested_parameters.filter =
            opcua::types::ExtensionObject::new(opcua::types::DataChangeFilter {
                trigger: opcua::types::DataChangeTrigger::StatusValue,
                deadband_type: 1,
                deadband_value: config
                    .absolute_deadband
                    .parse()
                    .map_err(|_| error("Invalid absolute deadband"))?,
            });
    }
    Ok(item)
}

async fn validate_deadband_type(
    session: &opcua::client::Session,
    limit: Duration,
    node: &str,
) -> Result<Option<String>> {
    use opcua::types::{StatusCode, VariantScalarTypeId as Scalar, VariantTypeId};
    let values = timeout(
        limit,
        session.read(
            &[parse_node_id(node)?.into()],
            TimestampsToReturn::Neither,
            0.0,
        ),
    )
    .await
    .map_err(|_| RuntimeError::Timeout)?
    .map_err(|e| error(e.to_string()))?;
    let value = values
        .first()
        .ok_or_else(|| error("Empty deadband type inspection"))?;
    let status = value.status.unwrap_or(StatusCode::Good);
    if !status.is_good() {
        return Ok(Some(format!("Filter preflight read: {status}")));
    }
    let numeric = value.value.as_ref().is_some_and(|value| {
        matches!(
            value.type_id(),
            VariantTypeId::Scalar(
                Scalar::SByte
                    | Scalar::Byte
                    | Scalar::Int16
                    | Scalar::UInt16
                    | Scalar::Int32
                    | Scalar::UInt32
                    | Scalar::Int64
                    | Scalar::UInt64
                    | Scalar::Float
                    | Scalar::Double
            )
        )
    });
    Ok((!numeric).then(|| "Client validation: absolute deadband requires a numeric scalar".into()))
}

async fn remove_obsolete_points(
    session: &opcua::client::Session,
    deadline: Duration,
    group: &MonitorGroup,
    config: &OpcUaMonitorGroup,
) -> Result<()> {
    let wanted: BTreeSet<_> = config.nodes.iter().cloned().collect();
    let removed: Vec<_> = group
        .points
        .lock()
        .unwrap()
        .iter()
        .filter(|(n, _)| !wanted.contains(*n))
        .filter_map(|(_, p)| p.remote_id)
        .collect();
    if !removed.is_empty() {
        let result = timeout(
            deadline,
            session.delete_monitored_items(group.remote_id, &removed),
        )
        .await
        .map_err(|_| RuntimeError::Timeout)?
        .map_err(|e| error(e.to_string()))?;
        if result.len() != removed.len() || result.iter().any(opcua::types::StatusCode::is_bad) {
            return Err(error("Server did not confirm monitored item removal"));
        }
    }
    group
        .points
        .lock()
        .unwrap()
        .retain(|n, _| wanted.contains(n));
    Ok(())
}

fn creation_metadata(
    result: &opcua::types::MonitoredItemCreateResult,
) -> BTreeMap<String, DataValue> {
    BTreeMap::from([
        (
            "creation_status".into(),
            DataValue::Text(result.status_code.to_string()),
        ),
        (
            "good".into(),
            DataValue::Boolean(result.status_code.is_good()),
        ),
        (
            "status".into(),
            DataValue::Text(if result.status_code.is_good() {
                "Waiting for first value".into()
            } else {
                result.status_code.to_string()
            }),
        ),
        (
            "revised_sampling_ms".into(),
            DataValue::Float(result.revised_sampling_interval),
        ),
        (
            "revised_queue_size".into(),
            DataValue::Unsigned(u64::from(result.revised_queue_size)),
        ),
    ])
}
