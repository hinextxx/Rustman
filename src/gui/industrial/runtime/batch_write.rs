use super::*;
use rustman_iot_application::batch_write::{WritePlan, WriteSequence};

impl RuntimeState {
    pub(super) async fn write_batch(
        &mut self,
        plan: WritePlan,
        run_id: String,
        cancel: tokio_util::sync::CancellationToken,
        events: &EventSender,
    ) -> Result<(), String> {
        if self.session_protocol.as_ref() != Some(plan.protocol()) {
            return Err("Connect to the batch protocol first".into());
        }
        if self.points.is_some() || !self.monitor_groups.is_empty() {
            return Err("Stop acquisition and monitoring before a write batch".into());
        }
        let session_id = self.session_id.clone().ok_or("No industrial session")?;
        let mut sequence = WriteSequence::new(plan);
        while let Some(request) = sequence.next_request(
            cancel.is_cancelled()
                || self.client_revision != self.revisions.current(IndustrialOwner::Client),
        ) {
            let _ = events.try_send(IndustrialEvent::BatchWriteProgress {
                run_id: run_id.clone(),
                report: sequence.report(),
            });
            // Drain the ordered reply even after cancellation; never retry ambiguous writes.
            let result = self
                .worker_request(
                    BackendCommand::Execute {
                        session_id: session_id.clone(),
                        request,
                    },
                    events,
                )
                .await;
            let result = match result {
                Ok(BackendResult::Operation(_)) => Ok(()),
                Ok(_) => Err("Unexpected worker reply; device state is uncertain".into()),
                Err(error) => Err(error.to_string()),
            };
            let failed = result.is_err();
            sequence.complete(result);
            if failed {
                let _ = self.disconnect(events).await;
            }
        }
        let _ = events
            .send(IndustrialEvent::BatchWriteProgress {
                run_id,
                report: sequence.report(),
            })
            .await;
        Ok(())
    }
}
