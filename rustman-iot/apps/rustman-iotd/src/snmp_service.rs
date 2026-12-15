use super::{Backend, BackendFailure, BackendFailureKind, BackendResult, RunningSimulator};
use rustman_iot_api::snmp::service::{SnmpAgentStart, SnmpAgentValue};
use rustman_protocol_snmp::service::SnmpAgentService;
use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc,
};

static NEXT_AGENT_ID: AtomicU64 = AtomicU64::new(1);

fn invalid(message: impl Into<String>) -> BackendFailure {
    BackendFailure::new(BackendFailureKind::InvalidRequest, message)
}

impl Backend {
    pub(super) async fn start_snmp_agent(
        &self,
        config: SnmpAgentStart,
    ) -> Result<BackendResult, BackendFailure> {
        let _change = self.service_changes.lock().await;
        config.validate().map_err(invalid)?;
        if self
            .simulators
            .read()
            .await
            .values()
            .filter(|service| matches!(service, RunningSimulator::Snmp(_)))
            .count()
            >= 8
        {
            return Err(invalid(
                "At most eight independent SNMP agents may run in one backend",
            ));
        }
        let sequence = NEXT_AGENT_ID
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |value| {
                value.checked_add(1)
            })
            .map_err(|_| {
                invalid("SNMP service identity limit reached; restart the backend explicitly")
            })?;
        let service = SnmpAgentService::start(&config).await.map_err(invalid)?;
        let id = format!("snmp-agent-{sequence}");
        let running = RunningSimulator::Snmp(Arc::new(service));
        let info = running.info(&id);
        self.simulators.write().await.insert(id, running);
        Ok(BackendResult::SimulatorStarted(info))
    }

    async fn snmp_agent(&self, id: &str) -> Result<Arc<SnmpAgentService>, BackendFailure> {
        match self.simulators.read().await.get(id) {
            Some(RunningSimulator::Snmp(service)) => Ok(service.clone()),
            _ => Err(BackendFailure::new(
                BackendFailureKind::SimulatorUnavailable,
                "The requested SNMP agent is no longer available",
            )),
        }
    }

    pub(super) async fn update_snmp_agent(
        &self,
        id: &str,
        oid: &str,
        value: SnmpAgentValue,
    ) -> Result<BackendResult, BackendFailure> {
        let _change = self.service_changes.lock().await;
        self.snmp_agent(id)
            .await?
            .update(oid, value)
            .await
            .map_err(invalid)?;
        Ok(BackendResult::SnmpAgentValueUpdated)
    }

    pub(super) async fn snmp_agent_points(
        &self,
        id: &str,
    ) -> Result<BackendResult, BackendFailure> {
        let _change = self.service_changes.lock().await;
        self.snmp_agent(id)
            .await?
            .points()
            .map(BackendResult::SnmpAgentPoints)
            .map_err(invalid)
    }
}
