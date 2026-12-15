use super::{BacnetTarget, BACnetClient, BipTransport, BacnetIpClient, Result, parse_target, RuntimeError, timeout, Arc, Duration, workflows, decode_property_values};
use bacnet_client::client::{
    ManagedCOVSubscription, ManagedCOVSubscriptionEvent, ManagedCOVSubscriptionOptions,
    ReceivedCOVNotification,
};
use rustman_iot_api::bacnet::{BacnetLease, BacnetProperty, BacnetReply, MAX_SUBSCRIPTIONS};
use std::collections::BTreeMap;
use std::time::Instant;
use tokio::sync::broadcast;

struct Lease {
    target: BacnetTarget,
    name: String,
    expires: Instant,
    lifetime: u32,
    managed: Option<ManagedCOVSubscription>,
}

pub(super) struct CovState {
    receiver: broadcast::Receiver<ReceivedCOVNotification>,
    leases: BTreeMap<u32, Lease>,
    samples: BTreeMap<String, BacnetProperty>,
    next_id: u32,
    dropped: u64,
    closed: bool,
}

impl CovState {
    pub(super) fn new(client: &BACnetClient<BipTransport>) -> Self {
        Self {
            receiver: client.cov_notifications(),
            leases: BTreeMap::new(),
            samples: BTreeMap::new(),
            next_id: 1,
            dropped: 0,
            closed: false,
        }
    }
}

impl BacnetIpClient {
    pub(super) async fn subscribe(
        &mut self,
        name: String,
        lifetime: u32,
        renew: bool,
    ) -> Result<BacnetReply> {
        let target = parse_target(&name)?;
        if target.property_identifier != bacnet_types::enums::PropertyIdentifier::PRESENT_VALUE
            || target.array_index.is_some()
        {
            return Err(RuntimeError::Operation(
                "Object COV watches present-value; property-specific COV is not enabled".into(),
            ));
        }
        if self
            .cov
            .leases
            .values()
            .any(|l| l.target.object_identifier == target.object_identifier)
        {
            return Err(RuntimeError::Operation(
                "Already subscribed to this object; unsubscribe before changing its lease".into(),
            ));
        }
        if self.cov.leases.len() >= MAX_SUBSCRIPTIONS {
            return Err(RuntimeError::Operation(
                "Maximum 16 COV objects per connection".into(),
            ));
        }
        let id = self.cov.next_id;
        self.cov.next_id = id
            .checked_add(1)
            .ok_or_else(|| RuntimeError::Operation("COV process ID exhausted; reconnect".into()))?;
        let managed = if renew {
            Some(
                timeout(
                    self.timeout,
                    Arc::clone(&self.client).manage_cov_subscription(
                        &self.destination_mac,
                        id,
                        target.object_identifier,
                        false,
                        lifetime,
                        ManagedCOVSubscriptionOptions::default()
                            .with_renewal_margin(Duration::from_secs(u64::from(lifetime / 2))),
                    ),
                )
                .await
                .map_err(|_| RuntimeError::Timeout)?
                .map_err(|e| RuntimeError::Operation(e.to_string()))?,
            )
        } else {
            timeout(
                self.timeout,
                self.client.subscribe_cov(
                    &self.destination_mac,
                    id,
                    target.object_identifier,
                    false,
                    Some(lifetime),
                ),
            )
            .await
            .map_err(|_| RuntimeError::Timeout)?
            .map_err(|e| RuntimeError::Operation(e.to_string()))?;
            None
        };
        self.cov.leases.insert(
            id,
            Lease {
                target,
                name,
                expires: Instant::now() + Duration::from_secs(u64::from(lifetime)),
                lifetime,
                managed,
            },
        );
        let mut reply = self.notifications();
        reply.message = "COV acknowledged; waiting for notifications (no read polling)".into();
        Ok(reply)
    }

    pub(super) async fn unsubscribe(&mut self, name: &str) -> Result<BacnetReply> {
        let target = parse_target(name)?;
        let id = self
            .cov
            .leases
            .iter()
            .find(|(_, l)| l.target.object_identifier == target.object_identifier)
            .map(|(id, _)| *id)
            .ok_or_else(|| RuntimeError::Operation("No COV subscription for this object".into()))?;
        let lease = self.cov.leases.remove(&id).expect("located lease");
        if let Some(managed) = lease.managed {
            managed.stop().await;
        }
        self.cov.samples.remove(&lease.name);
        let result = timeout(
            self.timeout,
            self.client
                .unsubscribe_cov(&self.destination_mac, id, target.object_identifier),
        )
        .await;
        let mut reply = self.notifications();
        reply.message = match result {
            Ok(Ok(())) => "COV unsubscribed; local values removed".into(),
            _ => "Local COV stopped; remote cancellation unconfirmed, finite lease will expire"
                .into(),
        };
        Ok(reply)
    }

    pub(super) fn notifications(&mut self) -> BacnetReply {
        for _ in 0..256 {
            let received = match self.cov.receiver.try_recv() {
                Ok(v) => v,
                Err(broadcast::error::TryRecvError::Lagged(count)) => {
                    self.cov.dropped = self.cov.dropped.saturating_add(count);
                    continue;
                }
                Err(broadcast::error::TryRecvError::Closed) => {
                    self.cov.closed = true;
                    break;
                }
                Err(broadcast::error::TryRecvError::Empty) => break,
            };
            let notification = received.notification;
            let Some(lease) = self
                .cov
                .leases
                .get(&notification.subscriber_process_identifier)
            else {
                continue;
            };
            if received.source_mac.as_ref() != self.destination_mac
                || received.source_network.is_some()
                || notification.monitored_object_identifier != lease.target.object_identifier
                || lease.managed.is_none() && Instant::now() >= lease.expires
            {
                continue;
            }
            if let Some(value) = notification.list_of_values.iter().find(|v| {
                v.property_identifier == lease.target.property_identifier
                    && v.property_array_index == lease.target.array_index
            }) {
                let sample =
                    workflows::property(lease.name.clone(), decode_property_values(&value.value));
                self.cov.samples.insert(lease.name.clone(), sample);
            }
        }
        let leases = self
            .cov
            .leases
            .iter()
            .map(|(id, lease)| {
                let state = if self.cov.closed {
                    "Interrupted; notification receiver closed, reconnect required".into()
                } else if let Some(managed) = &lease.managed {
                    match managed.last_event() {
                        Some(ManagedCOVSubscriptionEvent::RenewalFailed { error }) => {
                            format!("Interrupted: {error}")
                        }
                        Some(ManagedCOVSubscriptionEvent::Renewed { .. }) => {
                            "Active; lease renewed".into()
                        }
                        _ if managed.is_finished() => "Interrupted; renewal task stopped".into(),
                        _ => "Active; automatic lease renewal".into(),
                    }
                } else if Instant::now() >= lease.expires {
                    "Expired; values stale".into()
                } else {
                    "Active; renewal disabled".into()
                };
                BacnetLease {
                    target: lease.name.clone(),
                    state,
                    process_id: *id,
                    requested_lifetime_s: lease.lifetime,
                    automatic_renewal: lease.managed.is_some(),
                    remaining_ms: lease.managed.is_none().then(|| {
                        u64::try_from(lease.expires.saturating_duration_since(Instant::now()).as_millis())
                            .unwrap_or(u64::MAX)
                    }),
                }
            })
            .collect();
        BacnetReply {
            message: if self.cov.closed {
                "COV receiver closed; reconnect required. No polling fallback.".into()
            } else if self.cov.dropped > 0 {
                format!("COV receiver dropped {} notifications this session; displayed values may have gaps. No polling fallback.", self.cov.dropped)
            } else {
                "COV notifications; no ReadProperty traffic".into()
            },
            properties: self.cov.samples.values().cloned().collect(),
            leases,
            ..BacnetReply::default()
        }
    }

    pub(super) async fn stop_cov(&mut self) -> Result<()> {
        let leases = std::mem::take(&mut self.cov.leases);
        self.cov.samples.clear();
        // Join all renewal tasks before closing their shared client socket.
        let mut targets = Vec::new();
        for (id, lease) in leases {
            if let Some(managed) = lease.managed {
                managed.stop().await;
            }
            targets.push((id, lease.target.object_identifier));
        }
        timeout(self.timeout, async {
            for (id, object) in targets {
                self.client
                    .unsubscribe_cov(&self.destination_mac, id, object)
                    .await
                    .map_err(|e| RuntimeError::Operation(e.to_string()))?;
            }
            Ok(())
        })
        .await
        .map_err(|_| RuntimeError::Timeout)?
    }
}
