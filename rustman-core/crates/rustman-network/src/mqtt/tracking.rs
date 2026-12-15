//! Correlate one serialized adapter operation using upstream-assigned packet IDs.
use std::sync::{Arc, Mutex};

use rumqttc::{Event, Incoming, Outgoing, QoS, SubscribeReasonCode};
use rustman_protocol_api::{MqttAction, MqttConfirmation, MqttQos};
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

#[derive(Default, Clone)]
pub(super) struct Tracker {
    pending: Arc<Mutex<Option<Pending>>>,
    failure: Arc<Mutex<Option<MqttConfirmation>>>,
}

struct Pending {
    action: MqttAction,
    qos: QoS,
    packet_id: Option<u16>,
    result: oneshot::Sender<MqttConfirmation>,
}

/// Canceling after admission has an uncertain remote effect. Closing the session
/// prevents an abandoned command or late ACK from becoming a new operation.
pub(super) struct AdmissionGuard {
    tracker: Tracker,
    cancellation: CancellationToken,
    pub completed: bool,
    pub failure: MqttConfirmation,
}

impl Drop for AdmissionGuard {
    fn drop(&mut self) {
        if !self.completed {
            *self.tracker.failure.lock().expect("MQTT failure lock") = Some(self.failure.clone());
            self.cancellation.cancel();
        }
    }
}

impl Tracker {
    pub fn begin(
        &self,
        action: MqttAction,
        qos: QoS,
        cancellation: CancellationToken,
    ) -> (oneshot::Receiver<MqttConfirmation>, AdmissionGuard) {
        let (result, receiver) = oneshot::channel();
        *self.pending.lock().expect("MQTT tracker lock") = Some(Pending {
            action,
            qos,
            packet_id: None,
            result,
        });
        (
            receiver,
            AdmissionGuard {
                tracker: self.clone(),
                cancellation,
                completed: false,
                failure: MqttConfirmation::Interrupted,
            },
        )
    }

    pub fn terminal_failure(&self) -> Option<MqttConfirmation> {
        self.failure.lock().expect("MQTT failure lock").clone()
    }

    pub fn finish(&self, confirmation: MqttConfirmation) {
        if let Some(pending) = self.pending.lock().expect("MQTT tracker lock").take() {
            let _ = pending.result.send(confirmation);
        }
    }

    pub fn observe(&self, event: &Event) {
        let mut slot = self.pending.lock().expect("MQTT tracker lock");
        let Some(pending) = slot.as_mut() else {
            return;
        };
        let outgoing_id = match (pending.action, event) {
            (MqttAction::Publish, Event::Outgoing(Outgoing::Publish(id)))
            | (MqttAction::Subscribe, Event::Outgoing(Outgoing::Subscribe(id)))
            | (MqttAction::Unsubscribe, Event::Outgoing(Outgoing::Unsubscribe(id))) => Some(*id),
            _ => None,
        };
        if pending.packet_id.is_none() {
            pending.packet_id = outgoing_id;
        }
        let Some(id) = pending.packet_id else {
            return;
        };
        let confirmation = match (pending.action, event) {
            (MqttAction::Publish, Event::Outgoing(Outgoing::Publish(0)))
                if pending.qos == QoS::AtMostOnce =>
            {
                Some(MqttConfirmation::Transmitted)
            }
            (MqttAction::Publish, Event::Incoming(Incoming::PubAck(ack)))
                if ack.pkid == id && pending.qos == QoS::AtLeastOnce =>
            {
                Some(MqttConfirmation::Acknowledged { granted_qos: None })
            }
            (MqttAction::Publish, Event::Incoming(Incoming::PubComp(ack)))
                if ack.pkid == id && pending.qos == QoS::ExactlyOnce =>
            {
                Some(MqttConfirmation::Acknowledged { granted_qos: None })
            }
            (MqttAction::Subscribe, Event::Incoming(Incoming::SubAck(ack))) if ack.pkid == id => {
                Some(match ack.return_codes.as_slice() {
                    [SubscribeReasonCode::Success(qos)] if (*qos as u8) <= pending.qos as u8 => {
                        MqttConfirmation::Acknowledged {
                            granted_qos: Some(domain_qos(*qos)),
                        }
                    }
                    _ => MqttConfirmation::Rejected,
                })
            }
            (MqttAction::Unsubscribe, Event::Incoming(Incoming::UnsubAck(ack)))
                if ack.pkid == id =>
            {
                Some(MqttConfirmation::Acknowledged { granted_qos: None })
            }
            _ => None,
        };
        if let Some(confirmation) = confirmation {
            if let Some(pending) = slot.take() {
                let _ = pending.result.send(confirmation);
            }
        }
    }
}

pub(super) const fn domain_qos(qos: QoS) -> MqttQos {
    match qos {
        QoS::AtMostOnce => MqttQos::AtMostOnce,
        QoS::AtLeastOnce => MqttQos::AtLeastOnce,
        QoS::ExactlyOnce => MqttQos::ExactlyOnce,
    }
}
