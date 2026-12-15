use super::GuiUpdate;
use tokio::sync::mpsc::Receiver;

const MAX_UPDATES_PER_TURN: usize = 32;

/// Streaming events must all be handled; yield periodically instead of coalescing them.
#[derive(Default)]
pub(crate) struct EventTurnBudget(usize);

impl EventTurnBudget {
    pub fn consume(&mut self) -> bool {
        self.0 += 1;
        if self.0 == MAX_UPDATES_PER_TURN {
            self.0 = 0;
            true
        } else {
            false
        }
    }
}

/// Coalesce only adjacent complete snapshots. Control events are ordering barriers.
/// The channel bounds queued updates; this budget bounds processing per UI turn.
pub(crate) async fn next_update_batch(
    receiver: &mut Receiver<GuiUpdate>,
) -> Option<Vec<GuiUpdate>> {
    let first = receiver.recv().await?;
    let mut updates = vec![first];
    let mut received = 1;
    while received < MAX_UPDATES_PER_TURN {
        let Ok(update) = receiver.try_recv() else {
            break;
        };
        received += 1;
        if matches!(update, GuiUpdate::Snapshot(_))
            && matches!(updates.last(), Some(GuiUpdate::Snapshot(_)))
        {
            *updates.last_mut().expect("the batch is nonempty") = update;
        } else {
            updates.push(update);
        }
    }
    Some(updates)
}
