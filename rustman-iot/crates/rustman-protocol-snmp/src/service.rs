//! Independent read-only agent through upstream handlers, VACM and UDP ownership.
use async_snmp::{
    agent::SecurityModel,
    handler::{
        BoxFuture, GetNextResult, GetResult, HandlerError, HandlerResult, MibHandler, OidTable,
        RequestContext,
    },
    Agent, DecodeConfig, Oid, SecurityLevel, Value, VarBind,
};
use rustman_iot_api::snmp::service::{
    SnmpAgentDefinition, SnmpAgentPoint, SnmpAgentStart, SnmpAgentValue,
};
use std::{
    net::SocketAddr,
    sync::{Arc, RwLock},
    time::Duration,
};
use tokio::{sync::Mutex, task::JoinHandle, time::timeout};

struct Table {
    runtime: SnmpAgentDefinition,
    index: OidTable<Value>,
}

struct Values(RwLock<Table>);

impl MibHandler for Values {
    fn get<'a>(
        &'a self,
        _: &'a RequestContext,
        oid: &'a Oid,
    ) -> BoxFuture<'a, HandlerResult<GetResult>> {
        Box::pin(async move {
            let table = self
                .0
                .read()
                .map_err(|_| HandlerError::new("SNMP value table unavailable"))?;
            Ok(table
                .index
                .get(oid)
                .cloned()
                .map_or(GetResult::NoSuchObject, GetResult::Value))
        })
    }

    fn get_next<'a>(
        &'a self,
        _: &'a RequestContext,
        oid: &'a Oid,
    ) -> BoxFuture<'a, HandlerResult<GetNextResult>> {
        Box::pin(async move {
            let table = self
                .0
                .read()
                .map_err(|_| HandlerError::new("SNMP value table unavailable"))?;
            Ok(table
                .index
                .get_next(oid)
                .map_or(GetNextResult::EndOfMibView, |(oid, value)| {
                    GetNextResult::Value(VarBind::new(oid.clone(), value.clone()))
                }))
        })
    }
}

struct Active {
    agent: Arc<Agent>,
    task: JoinHandle<Result<(), String>>,
}

impl Drop for Active {
    fn drop(&mut self) {
        self.agent.cancel();
        self.task.abort();
    }
}

pub struct SnmpAgentService {
    address: SocketAddr,
    values: Arc<Values>,
    active: Mutex<Option<Active>>,
}

impl SnmpAgentService {
    /// Starts one explicitly admitted v2c read-only listener, without notifications.
    ///
    /// # Errors
    /// Rejects unqualified definitions/security before binding; bind errors omit credentials.
    pub async fn start(config: &SnmpAgentStart) -> Result<Self, String> {
        config.validate()?;
        let (subtree, table) = prepare(&config.definition)?;
        let values = Arc::new(Values(RwLock::new(table)));
        let agent = Arc::new(
            Agent::builder()
                .bind(config.definition.bind.to_string())
                .community(config.community.as_str())
                .without_builtin_handlers()
                .handler(subtree.clone(), values.clone())
                .decode_config(DecodeConfig::STRICT)
                .max_message_size(8192)
                .max_concurrent_requests(Some(8))
                .request_deadline(Some(Duration::from_secs(1)))
                .response_send_timeout(Duration::from_millis(500))
                .vacm(|v| {
                    v.group(config.community.clone(), SecurityModel::V2c, "readers")
                        .access(
                            "readers",
                            SecurityModel::V2c,
                            SecurityLevel::NoAuthNoPriv,
                            |a| a.read_view("configured"),
                        )
                        .view("configured", |v| v.include(subtree))
                })
                .build()
                .await
                .map_err(|error| safe_service_error(&error))?,
        );
        let address = agent.local_addr();
        let running = agent.clone();
        let task = tokio::spawn(async move {
            running
                .run()
                .await
                .map_err(|error| safe_service_error(&error))
        });
        Ok(Self {
            address,
            values,
            active: Mutex::new(Some(Active { agent, task })),
        })
    }

    pub fn address(&self) -> SocketAddr {
        self.address
    }

    /// Reads the current local table. These values are not saved seeds or peer observations.
    ///
    /// # Errors
    /// Rejects a failed table lock rather than returning an empty successful snapshot.
    pub fn points(&self) -> Result<Vec<SnmpAgentPoint>, String> {
        self.values
            .0
            .read()
            .map(|table| table.runtime.points.clone())
            .map_err(|_| "SNMP value table unavailable".into())
    }

    /// Changes an existing local value, preserving its wire kind. Never sends a SET or notification.
    ///
    /// # Errors
    /// Rejects inactive services, missing OIDs, type changes and exceeded byte budgets atomically.
    pub async fn update(&self, oid: &str, value: SnmpAgentValue) -> Result<(), String> {
        let active = self.active.lock().await;
        if active.as_ref().is_none_or(|active| {
            active.task.is_finished() || active.agent.cancellation_token().is_cancelled()
        }) {
            return Err("SNMP agent is not running; start it explicitly".into());
        }
        let key = canonical_oid(oid)?;
        let wire = wire_value(&value)?;
        let mut table = self
            .values
            .0
            .write()
            .map_err(|_| "SNMP value table unavailable")?;
        let mut next = table.runtime.clone();
        let point = next
            .points
            .iter_mut()
            .find(|point| point.oid == oid)
            .ok_or("SNMP runtime update requires an existing configured OID")?;
        if std::mem::discriminant(&point.value) != std::mem::discriminant(&value) {
            return Err("Stop the agent before changing a configured SNMP wire type".into());
        }
        point.value = value;
        next.validate()?;
        table.index.insert(key, wire);
        table.runtime = next;
        Ok(())
    }

    /// Cancels, joins and releases all listener owners. Repeated completed shutdown is harmless.
    ///
    /// # Errors
    /// Reports task/timeout failures after local cleanup rather than claiming graceful completion.
    pub async fn shutdown(&self) -> Result<(), String> {
        let mut active = self.active.lock().await;
        let Some(running) = active.as_mut() else {
            return Ok(());
        };
        running.agent.cancel();
        let result = match timeout(Duration::from_secs(2), &mut running.task).await {
            Ok(Ok(result)) => result,
            Ok(Err(_)) => Err("SNMP agent task failed during shutdown".into()),
            Err(_) => {
                running.task.abort();
                let _ = (&mut running.task).await;
                Err("SNMP agent shutdown timed out; local task was retired".into())
            }
        };
        active.take();
        result
    }
}

fn prepare(definition: &SnmpAgentDefinition) -> Result<(Oid, Table), String> {
    let subtree = canonical_oid(&definition.subtree)?;
    let mut index = OidTable::new();
    for point in &definition.points {
        let oid = canonical_oid(&point.oid)?;
        if !oid.starts_with(&subtree) {
            return Err("Every SNMP agent point must belong to the configured read subtree".into());
        }
        index.insert(oid, wire_value(&point.value)?);
    }
    Ok((
        subtree,
        Table {
            runtime: definition.clone(),
            index,
        },
    ))
}

fn canonical_oid(text: &str) -> Result<Oid, String> {
    let oid: Oid = text.parse().map_err(|_| "Invalid numeric SNMP agent OID")?;
    if oid.to_string() != text {
        return Err(
            "SNMP agent OIDs must use canonical numeric notation without leading dots or zeros"
                .into(),
        );
    }
    Ok(oid)
}

pub(super) fn wire_value(value: &SnmpAgentValue) -> Result<Value, String> {
    value.validate()?;
    Ok(match value {
        SnmpAgentValue::Integer(v) => Value::Integer(*v),
        SnmpAgentValue::OctetString(v) => Value::OctetString(v.clone().into()),
        SnmpAgentValue::ObjectIdentifier(v) => Value::ObjectIdentifier(canonical_oid(v)?),
        SnmpAgentValue::IpAddress(v) => Value::IpAddress(v.octets()),
        SnmpAgentValue::Counter32(v) => Value::Counter32(*v),
        SnmpAgentValue::Gauge32(v) => Value::Gauge32(*v),
        SnmpAgentValue::TimeTicks(v) => Value::TimeTicks(*v),
        SnmpAgentValue::Counter64(v) => Value::Counter64(*v),
    })
}

fn safe_service_error(error: &async_snmp::Error) -> String {
    format!("SNMP agent {} failure", error.kind().as_str())
}
