//! Deterministic acceptance faults using real Tokio admission permits.
use super::*;

#[derive(Clone, Default)]
pub(super) struct FaultControls {
    permits: Arc<Mutex<Vec<mpsc::OwnedPermit<Slot>>>>,
    save: Arc<Mutex<Option<CancellationToken>>>,
}

impl FaultControls {
    pub(super) fn release(&self) {
        self.permits.lock().unwrap().clear();
        if let Some(token) = self.save.lock().unwrap().take() {
            token.cancel();
        }
    }
}

impl GuiIntentSender {
    pub(crate) fn acceptance_fill_admission(&self) -> usize {
        let mut tail = self.tail.lock().unwrap();
        *tail = Weak::new();
        let mut permits = self.controls.faults.permits.lock().unwrap();
        while let Ok(permit) = self.sender.clone().try_reserve_owned() {
            permits.push(permit);
        }
        permits.len()
    }

    pub(crate) fn acceptance_delay_save(&self) {
        let mut gate = self.controls.faults.save.lock().unwrap();
        if gate.is_none() {
            *gate = Some(CancellationToken::new());
        }
    }

    pub(crate) fn acceptance_release(&self) {
        self.controls.faults.release();
    }
}

impl CommandControls {
    pub(crate) async fn acceptance_before_save(&self) {
        let token = self.faults.save.lock().unwrap().clone();
        if let Some(token) = token {
            // Delay before the write; never abandon a real transaction to fake latency.
            let _ =
                tokio::time::timeout(std::time::Duration::from_secs(30), token.cancelled()).await;
            self.faults.release();
        }
    }
}
