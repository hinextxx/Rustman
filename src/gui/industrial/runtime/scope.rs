use super::*;
use std::sync::{Arc, atomic::{AtomicU64, Ordering}};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IndustrialOwner { Client, Service }

impl IndustrialOwner {
    pub(crate) fn index(self) -> usize { match self { Self::Client => 0, Self::Service => 1 } }
    pub(crate) fn label(self) -> &'static str { match self { Self::Client => "Client Diagnostics", Self::Service => "Service Traffic" } }
}

#[derive(Clone, Default)]
pub(super) struct Revisions { client: Arc<AtomicU64>, service: Arc<AtomicU64> }

impl Revisions {
    fn counter(&self, owner: IndustrialOwner) -> &AtomicU64 {
        match owner { IndustrialOwner::Client => &self.client, IndustrialOwner::Service => &self.service }
    }
    pub fn current(&self, owner: IndustrialOwner) -> u64 { self.counter(owner).load(Ordering::SeqCst) }
    pub fn admit(&self, command: &IndustrialCommand) -> (IndustrialOwner, u64) {
        let owner = command.owner();
        let revision = if command.replaces_scope() {
            self.counter(owner).fetch_add(1, Ordering::SeqCst) + 1
        } else { self.current(owner) };
        (owner, revision)
    }
}

impl IndustrialCommand {
    pub(super) fn owner(&self) -> IndustrialOwner {
        match self {
            Self::WatchSimulation(_) | Self::RefreshSimulation { .. } | Self::ControlSimulation { .. }
            | Self::StartIec104Simulator { .. } | Self::StartDlt645Simulator { .. }
            | Self::StartModbusSimulator { .. } | Self::StartOpcUaSimulator { .. }
            | Self::StartEthernetIpSimulator { .. } | Self::StartBacnetIpSimulator { .. }
            | Self::StartSiemensS7Simulator { .. } | Self::StartOmronFinsSimulator { .. }
            | Self::StartMitsubishiMcSimulator { .. } | Self::StopSimulator => IndustrialOwner::Service,
            _ => IndustrialOwner::Client,
        }
    }
    fn replaces_scope(&self) -> bool {
        matches!(self, Self::ConnectIec104 { .. } | Self::ConnectModbus { .. }
            | Self::ConnectOpcUa { .. } | Self::ConnectEthernetIp { .. } | Self::ConnectBacnetIp { .. }
            | Self::ConnectSiemensS7 { .. } | Self::ConnectOmronFins { .. } | Self::ConnectMitsubishiMc { .. }
            | Self::Disconnect | Self::StartIec104Simulator { .. } | Self::StartDlt645Simulator { .. }
            | Self::StartModbusSimulator { .. } | Self::StartOpcUaSimulator { .. }
            | Self::StartEthernetIpSimulator { .. } | Self::StartBacnetIpSimulator { .. }
            | Self::StartSiemensS7Simulator { .. } | Self::StartOmronFinsSimulator { .. }
            | Self::StartMitsubishiMcSimulator { .. } | Self::StopSimulator)
    }
}

pub(super) struct QueuedCommand {
    pub command: IndustrialCommand,
    pub owner: IndustrialOwner,
    pub revision: u64,
}

#[derive(Clone)]
pub(super) struct EventSender {
    tx: mpsc::Sender<IndustrialEvent>,
    scope: Option<(IndustrialOwner, u64)>,
}

impl EventSender {
    pub fn scoped(tx: &mpsc::Sender<IndustrialEvent>, owner: IndustrialOwner, revision: u64) -> Self {
        Self { tx: tx.clone(), scope: Some((owner, revision)) }
    }
    fn wrap(&self, event: IndustrialEvent) -> IndustrialEvent {
        match self.scope {
            Some((owner, revision)) => IndustrialEvent::Scoped { owner, revision, event: Box::new(event) },
            None => event,
        }
    }
    pub fn capacity(&self) -> usize { self.tx.capacity() }
    pub fn max_capacity(&self) -> usize { self.tx.max_capacity() }
    pub fn try_send(&self, event: IndustrialEvent) -> Result<(), ()> {
        self.tx.try_send(self.wrap(event)).map_err(|_| ())
    }
    pub async fn send(&self, event: IndustrialEvent) -> Result<(), Box<mpsc::error::SendError<IndustrialEvent>>> {
        self.tx.send(self.wrap(event)).await.map_err(Box::new)
    }
}
