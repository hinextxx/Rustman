use super::{Backend, BackendFailure, BackendFailureKind, BackendResult};
use rustman_iot_api::snmp::notification::{SnmpNotificationSend, SnmpReceiverStart};
use rustman_protocol_snmp::notification::{self, SnmpNotificationReceiver};
use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc,
};

static NEXT_RECEIVER: AtomicU64 = AtomicU64::new(1);
fn invalid(message: impl Into<String>) -> BackendFailure {
    BackendFailure::new(BackendFailureKind::InvalidRequest, message)
}
fn missing() -> BackendFailure {
    BackendFailure::new(
        BackendFailureKind::SimulatorUnavailable,
        "SNMP notification receiver is no longer available",
    )
}
impl Backend {
    pub(super) async fn start_snmp_receiver(
        &self,
        config: SnmpReceiverStart,
    ) -> Result<BackendResult, BackendFailure> {
        let _change = self.service_changes.lock().await;
        config.validate().map_err(invalid)?;
        if self.snmp_receivers.read().await.len() >= 4 {
            return Err(invalid(
                "At most four SNMP notification receivers may run in one backend",
            ));
        }
        let sequence = NEXT_RECEIVER
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
            .map_err(|_| invalid("SNMP receiver identity budget exhausted; restart explicitly"))?;
        let receiver = SnmpNotificationReceiver::start(&config)
            .await
            .map_err(invalid)?;
        let bind = receiver.address();
        let receiver_id = format!("snmp-receiver-{sequence}");
        self.snmp_receivers
            .write()
            .await
            .insert(receiver_id.clone(), Arc::new(receiver));
        Ok(BackendResult::SnmpReceiverStarted { receiver_id, bind })
    }
    pub(super) async fn snmp_notifications(
        &self,
        id: &str,
        after: u64,
    ) -> Result<BackendResult, BackendFailure> {
        let _change = self.service_changes.lock().await;
        let receiver = self
            .snmp_receivers
            .read()
            .await
            .get(id)
            .cloned()
            .ok_or_else(missing)?;
        receiver
            .snapshot(after)
            .await
            .map(BackendResult::SnmpNotifications)
            .map_err(invalid)
    }
    pub(super) async fn stop_snmp_receiver(
        &self,
        id: &str,
    ) -> Result<BackendResult, BackendFailure> {
        let _change = self.service_changes.lock().await;
        let receiver = self
            .snmp_receivers
            .write()
            .await
            .remove(id)
            .ok_or_else(missing)?;
        receiver
            .shutdown()
            .await
            .map_err(|e| BackendFailure::new(BackendFailureKind::Internal, e))?;
        Ok(BackendResult::SnmpReceiverStopped)
    }
    pub(super) async fn send_snmp_notification(
        &self,
        config: SnmpNotificationSend,
    ) -> Result<BackendResult, BackendFailure> {
        config.validate().map_err(invalid)?;
        let _permit = self
            .snmp_sends
            .try_acquire()
            .map_err(|_| invalid("SNMP notification sender is busy; no operation queued"))?;
        notification::send(&config)
            .await
            .map(BackendResult::SnmpNotificationSent)
            .map_err(|error| BackendFailure::new(BackendFailureKind::Operation, error))
    }
    pub(super) async fn shutdown_snmp_receivers(&self) {
        let receivers = self
            .snmp_receivers
            .write()
            .await
            .drain()
            .map(|(_, owner)| owner)
            .collect::<Vec<_>>();
        for receiver in receivers {
            if let Err(error) = receiver.shutdown().await {
                tracing::warn!(%error, "SNMP receiver cleanup failed");
            }
        }
    }
}
