use async_snmp::{
    notification::{
        InformAckOutcome, NotificationAcceptance, NotificationReceiver, ReceivedNotification,
    },
    DecodeConfig, Version,
};
use rustman_iot_api::snmp::notification::{
    SnmpLocalAck, SnmpNotificationEvent, SnmpNotificationKind, SnmpNotificationSnapshot,
    SnmpReceiverStart, MAX_NOTIFICATION_BINDINGS, MAX_NOTIFICATION_BYTES,
    MAX_NOTIFICATION_HISTORY_BYTES, MAX_NOTIFICATION_ROWS,
};
use std::{
    collections::VecDeque,
    net::SocketAddr,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
use tokio::{sync::watch, task::JoinHandle, time::timeout};

#[derive(Default)]
struct History {
    events: VecDeque<(SnmpNotificationEvent, usize)>,
    bytes: usize,
    sequence: u64,
    evicted: u64,
    error: Option<String>,
}
struct Active {
    stop: watch::Sender<bool>,
    task: JoinHandle<()>,
}
impl Drop for Active {
    fn drop(&mut self) {
        let _ = self.stop.send(true);
        self.task.abort();
    }
}
pub struct SnmpNotificationReceiver {
    address: SocketAddr,
    history: Arc<Mutex<History>>,
    rejected: Arc<AtomicU64>,
    active: tokio::sync::Mutex<Option<Active>>,
}
impl SnmpNotificationReceiver {
    /// # Errors
    /// Rejects missing admission/credentials before binding and never starts implicitly.
    pub async fn start(config: &SnmpReceiverStart) -> Result<Self, String> {
        config.validate()?;
        let allowed = config.definition.allowed_sources.clone();
        let rejected = Arc::new(AtomicU64::new(0));
        let rejected_policy = rejected.clone();
        let receiver = NotificationReceiver::builder()
            .bind(config.definition.bind.to_string())
            .community(config.community.as_str())
            .decode_config(DecodeConfig::STRICT)
            .max_message_size(8192)
            .response_send_timeout(Duration::from_millis(250))
            .acceptance_policy(move |event| {
                let admitted = event.version == Version::V2c
                    && allowed.contains(&event.source.ip())
                    && event.varbinds.len() <= MAX_NOTIFICATION_BINDINGS
                    && event
                        .trap_oid()
                        .is_ok_and(|oid| oid.to_string().len() <= 1024)
                    && event
                        .varbinds
                        .iter()
                        .all(|v| v.oid.to_string().len() <= 1024)
                    && event
                        .varbinds
                        .iter()
                        .cloned()
                        .map(|v| crate::values::binding(v, 0))
                        .collect::<Result<Vec<_>, _>>()
                        .ok()
                        .and_then(|values| serde_json::to_vec(&values).ok())
                        .is_some_and(|bytes| bytes.len() <= MAX_NOTIFICATION_BYTES - 2048);
                if admitted {
                    NotificationAcceptance::Accept
                } else {
                    let _ =
                        rejected_policy.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |v| {
                            Some(v.saturating_add(1))
                        });
                    NotificationAcceptance::Reject
                }
            })
            .build()
            .await
            .map_err(|e| super::safe_error(&e))?;
        let address = receiver.local_addr();
        let history = Arc::new(Mutex::new(History::default()));
        let observations = history.clone();
        let (stop, mut stopped) = watch::channel(false);
        let task = tokio::spawn(async move {
            let result = async {
                loop {
                    let event = tokio::select! { biased;
                        _ = stopped.changed() => return Ok::<(), String>(()),
                        event = receiver.recv() => event.map_err(|e| super::safe_error(&e))?,
                    };
                    let mut event = convert(event)?;
                    let mut history = observations
                        .lock()
                        .map_err(|_| "SNMP notification history unavailable")?;
                    history.sequence = history
                        .sequence
                        .checked_add(1)
                        .ok_or("SNMP notification sequence exhausted")?;
                    event.sequence = history.sequence;
                    let bytes = serde_json::to_vec(&event)
                        .map_err(|_| "SNMP notification serialization failed")?
                        .len();
                    if bytes > MAX_NOTIFICATION_BYTES {
                        return Err("SNMP notification exceeded the admitted event budget".into());
                    }
                    while history.events.len() >= MAX_NOTIFICATION_ROWS
                        || history.bytes + bytes > MAX_NOTIFICATION_HISTORY_BYTES
                    {
                        let Some((_, removed)) = history.events.pop_front() else {
                            break;
                        };
                        history.bytes -= removed;
                        history.evicted = history.evicted.saturating_add(1);
                    }
                    history.bytes += bytes;
                    history.events.push_back((event, bytes));
                }
            }
            .await;
            if let Err(error) = result {
                if let Ok(mut history) = observations.lock() {
                    history.error = Some(error);
                }
            }
        });
        Ok(Self {
            address,
            history,
            rejected,
            active: tokio::sync::Mutex::new(Some(Active { stop, task })),
        })
    }
    pub fn address(&self) -> SocketAddr {
        self.address
    }

    /// # Errors
    /// Rejects stale/new-owner cursors and failed locks. Evictions are explicitly counted.
    pub async fn snapshot(&self, after: u64) -> Result<SnmpNotificationSnapshot, String> {
        let active = self.active.lock().await;
        let history = self
            .history
            .lock()
            .map_err(|_| "SNMP notification history unavailable")?;
        if after > history.sequence {
            return Err("Notification cursor belongs to another receiver generation".into());
        }
        Ok(SnmpNotificationSnapshot {
            events: history
                .events
                .iter()
                .filter(|(event, _)| event.sequence > after)
                .map(|(event, _)| event.clone())
                .collect(),
            last_sequence: history.sequence,
            evicted: history.evicted,
            policy_rejected: self.rejected.load(Ordering::Relaxed),
            running: active
                .as_ref()
                .is_some_and(|active| !active.task.is_finished()),
            error: history.error.clone(),
        })
    }

    /// # Errors
    /// Reports failed/timed-out cleanup after retiring the owned receive task/socket.
    pub async fn shutdown(&self) -> Result<(), String> {
        let mut active = self.active.lock().await;
        let Some(running) = active.as_mut() else {
            return Ok(());
        };
        let _ = running.stop.send(true);
        let result = match timeout(Duration::from_secs(2), &mut running.task).await {
            Ok(Ok(())) => Ok(()),
            Ok(Err(_)) => Err("SNMP notification receiver task failed".into()),
            Err(_) => {
                running.task.abort();
                let _ = (&mut running.task).await;
                Err("SNMP notification receiver cleanup timed out; owner retired".into())
            }
        };
        active.take();
        result
    }
}

fn convert(received: ReceivedNotification) -> Result<SnmpNotificationEvent, String> {
    let received_unix_ms = crate::values::receipt_ms()?;
    let event = received.notification;
    Ok(SnmpNotificationEvent {
        sequence: 0,
        kind: if event.is_confirmed() {
            SnmpNotificationKind::Inform
        } else {
            SnmpNotificationKind::Trap
        },
        source: received.source,
        received_unix_ms,
        trap_oid: event
            .trap_oid()
            .map_err(|_| "Invalid received notification OID")?
            .to_string(),
        uptime_ticks: event.uptime(),
        bindings: event
            .varbinds()
            .iter()
            .cloned()
            .map(|v| crate::values::binding(v, received_unix_ms))
            .collect::<Result<_, _>>()?,
        local_ack: match received.inform_ack {
            None => SnmpLocalAck::NotApplicable,
            Some(InformAckOutcome::Sent) => SnmpLocalAck::Sent,
            Some(InformAckOutcome::SuppressedBySize) => SnmpLocalAck::SuppressedBySize,
            Some(InformAckOutcome::Failed(_)) => SnmpLocalAck::Failed,
        },
    })
}
