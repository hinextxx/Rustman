//! Rustman station policy implemented through the upstream system-handler API.
use async_trait::async_trait;
use iec104::{
    asdu::Asdu,
    cot::Cot,
    rtu_server::{
        CounterInterrogationContext, RtuClockSyncSystemHandler, RtuCounterInterrogationHandler,
        RtuResetProcessSystemHandler, RtuSystemHandlers, SystemCommandContext,
    },
    server::{error::ServerError, ConnectionId, Server},
};
use std::sync::Arc;

pub(super) fn system_handlers() -> RtuSystemHandlers {
    RtuSystemHandlers::default()
        .with_clock_sync(Arc::new(RejectSystemChanges))
        .with_reset_process(Arc::new(RejectSystemChanges))
        .with_counter_interrogation(Arc::new(RejectSystemChanges))
}

struct RejectSystemChanges;

pub(super) fn commands(
    model: &super::model::StationModel,
    events: rustman_iot_simulator::SimulatorEventLog,
) -> Arc<dyn iec104::rtu_server::RtuCommandHandler> {
    let allowed = model
        .points
        .iter()
        .filter(|p| model.allow_controls && p.writable)
        .map(|p| {
            (
                p.address.common_address,
                p.address.information_object_address,
            )
        })
        .collect();
    Arc::new(DirectCommands { allowed, events })
}

struct DirectCommands {
    allowed: std::collections::BTreeSet<(u16, u32)>,
    events: rustman_iot_simulator::SimulatorEventLog,
}

#[async_trait]
impl iec104::rtu_server::RtuCommandHandler for DirectCommands {
    async fn handle_command(
        &self,
        ctx: iec104::rtu_server::CommandContext<'_>,
    ) -> iec104::rtu_server::CommandHandling {
        use iec104::{
            rtu_server::{MapCommandsToSameIoaMonitoring, RejectAllCommands},
            types::InformationObjects,
        };
        let target = match &ctx.asdu.information_objects {
            InformationObjects::CScNa1(v) if v.len() == 1 && v[0].object.sco.to_byte() <= 1 => {
                Some(v[0].address)
            }
            InformationObjects::CdcNa1(v)
                if v.len() == 1 && matches!(v[0].object.dco.to_byte(), 1 | 2) =>
            {
                Some(v[0].address)
            }
            InformationObjects::CSeNc1(v)
                if v.len() == 1
                    && v[0].object.qos.to_byte() == 0
                    && v[0].object.value.is_finite() =>
            {
                Some(v[0].address)
            }
            _ => None,
        };
        let admitted = !ctx.asdu.test
            && !ctx.asdu.sequence
            && !ctx.asdu.negative
            && ctx.asdu.cot == Cot::Activation
            && target.is_some_and(|ioa| self.allowed.contains(&(ctx.asdu.address_field, ioa)));
        let handling = if admitted {
            MapCommandsToSameIoaMonitoring.handle_command(ctx).await
        } else {
            RejectAllCommands.handle_command(ctx).await
        };
        self.events.record(rustman_iot_api::SimulatorEvent::new(
            rustman_iot_api::ProtocolId::Iec104,
            rustman_iot_api::SimulatorEventKind::Response,
            if handling.negative {
                "Direct control rejected by station policy"
            } else {
                "Direct control accepted; upstream sends confirmation but no activation termination"
            },
        ));
        handling
    }
}

async fn reject(server: &Server, id: ConnectionId, request: &Asdu) -> Result<(), ServerError> {
    let mut response = request.clone();
    response.negative = true;
    response.cot = Cot::ActivationConfirmation;
    server.send_asdu(id, response).await
}

#[async_trait]
impl RtuClockSyncSystemHandler for RejectSystemChanges {
    async fn handle_clock_sync(
        &self,
        ctx: &mut SystemCommandContext<'_>,
        server: &Server,
    ) -> Result<(), ServerError> {
        reject(server, ctx.connection_id, ctx.asdu).await
    }
}
#[async_trait]
impl RtuResetProcessSystemHandler for RejectSystemChanges {
    async fn handle_reset_process(
        &self,
        ctx: &mut SystemCommandContext<'_>,
        server: &Server,
    ) -> Result<(), ServerError> {
        reject(server, ctx.connection_id, ctx.asdu).await
    }
}
#[async_trait]
impl RtuCounterInterrogationHandler for RejectSystemChanges {
    async fn handle_counter_interrogation(
        &self,
        ctx: &mut CounterInterrogationContext<'_>,
        server: &Server,
    ) -> Result<(), ServerError> {
        reject(server, ctx.connection_id, ctx.asdu).await
    }
}
