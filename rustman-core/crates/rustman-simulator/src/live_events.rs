//! Bounded dispatch over Tokio channels; protocol framing stays in upstream adapters.
use rustman_simulator_api::{
    LiveEventTarget, LiveServiceEvent, MAX_LIVE_PEER_SELECTION, SimulatorError,
};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, Weak},
};
use tokio::sync::mpsc;

type Peers = BTreeMap<String, mpsc::Sender<Arc<LiveServiceEvent>>>;
#[derive(Clone, Default)]
pub(crate) struct LiveEvents(Arc<Mutex<Peers>>);
pub(crate) struct LiveReceiver {
    id: String,
    peers: Weak<Mutex<Peers>>,
    receiver: mpsc::Receiver<Arc<LiveServiceEvent>>,
}
impl LiveReceiver {
    pub async fn recv(&mut self) -> Result<LiveServiceEvent, ()> {
        self.receiver
            .recv()
            .await
            .map(|event| (*event).clone())
            .ok_or(())
    }
}
impl Drop for LiveReceiver {
    fn drop(&mut self) {
        if let Some(peers) = self.peers.upgrade() {
            peers
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&self.id);
        }
    }
}
impl LiveEvents {
    pub fn receivers(&self) -> usize {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).len()
    }
    pub fn peer_ids(&self) -> Vec<String> {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .keys()
            .cloned()
            .collect()
    }
    pub fn subscribe(&self) -> Result<LiveReceiver, SimulatorError> {
        let mut peers = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if peers.len() >= MAX_LIVE_PEER_SELECTION {
            return Err(SimulatorError::CapacityReached);
        }
        let id = uuid::Uuid::new_v4().to_string();
        let (sender, receiver) = mpsc::channel(32);
        peers.insert(id.clone(), sender);
        Ok(LiveReceiver {
            id,
            peers: Arc::downgrade(&self.0),
            receiver,
        })
    }
    pub fn send(&self, event: LiveServiceEvent) -> Result<usize, SimulatorError> {
        self.send_to(event, &LiveEventTarget::All)
    }
    pub fn send_to(
        &self,
        event: LiveServiceEvent,
        target: &LiveEventTarget,
    ) -> Result<usize, SimulatorError> {
        target.validate()?;
        let peers = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let selected: Vec<_> = peers
            .iter()
            .filter(|(id, _)| target.includes(id))
            .map(|(_, sender)| sender)
            .collect();
        if selected.is_empty() || target.selected_count().is_some_and(|n| n != selected.len()) {
            return Err(SimulatorError::Runtime("Selected stream receiver is unavailable; nothing queued. Refresh peers; no broadcast fallback.".into()));
        }
        // Reserve every bounded queue before publishing any copy. No await or retry.
        let permits = selected.into_iter().map(|sender| sender.try_reserve()).collect::<Result<Vec<_>,_>>()
            .map_err(|_| SimulatorError::Runtime("A selected stream queue is full or closed; nothing queued. No automatic retry.".into()))?;
        let count = permits.len();
        let event = Arc::new(event);
        for permit in permits {
            permit.send(event.clone());
        }
        Ok(count)
    }
}
