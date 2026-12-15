//! Deliver local simulator broadcasts to known loopback peers on ephemeral ports.
//! BVLL/NPDU encoding and all `BACnet` services remain owned by the upstream stack.
use bacnet_transport::{
    bip::BipTransport,
    port::{ReceivedNpdu, TransportPort},
};
use bacnet_types::error::Error;
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
};
use tokio::{sync::mpsc, task::JoinHandle};

pub(crate) struct SimulatorTransport {
    inner: BipTransport,
    loopback: bool,
    peers: Arc<Mutex<VecDeque<Vec<u8>>>>,
    task: Option<JoinHandle<()>>,
}
impl SimulatorTransport {
    pub(crate) fn new(inner: BipTransport, loopback: bool) -> Self {
        Self {
            inner,
            loopback,
            peers: Arc::default(),
            task: None,
        }
    }
}
impl TransportPort for SimulatorTransport {
    async fn start(&mut self) -> Result<mpsc::Receiver<ReceivedNpdu>, Error> {
        let mut incoming = self.inner.start().await?;
        if !self.loopback {
            return Ok(incoming);
        }
        let (tx, rx) = mpsc::channel(64);
        let peers = Arc::clone(&self.peers);
        self.task = Some(tokio::spawn(async move {
            while let Some(packet) = incoming.recv().await {
                let mac: &[u8] = &packet.source_mac;
                if mac.len() != 6 || mac[0] != 127 {
                    continue;
                }
                if let Ok(mut peers) = peers.lock() {
                    if !peers.iter().any(|p| p == mac) {
                        if peers.len() == 64 {
                            peers.pop_front();
                        }
                        peers.push_back(mac.to_vec());
                    }
                }
                if tx.send(packet).await.is_err() {
                    break;
                }
            }
        }));
        Ok(rx)
    }
    async fn stop(&mut self) -> Result<(), Error> {
        if let Some(task) = self.task.take() {
            task.abort();
            let _ = task.await;
        }
        self.inner.stop().await
    }
    fn abort(&mut self) {
        if let Some(task) = self.task.take() {
            task.abort();
        }
        self.inner.abort();
    }
    async fn send_unicast(&self, npdu: &[u8], mac: &[u8]) -> Result<(), Error> {
        self.inner.send_unicast(npdu, mac).await
    }
    async fn send_broadcast(&self, npdu: &[u8]) -> Result<(), Error> {
        if !self.loopback {
            return self.inner.send_broadcast(npdu).await;
        }
        let peers = self
            .peers
            .lock()
            .map_err(|_| Error::Encoding("Simulator peer lock poisoned".into()))?
            .clone();
        for peer in peers {
            self.inner.send_unicast(npdu, &peer).await?;
        }
        Ok(())
    }
    fn local_mac(&self) -> &[u8] {
        self.inner.local_mac()
    }
}
impl Drop for SimulatorTransport {
    fn drop(&mut self) {
        self.abort();
    }
}
