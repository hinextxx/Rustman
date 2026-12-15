//! Bounded desktop admission; Tokio owns queue capacity, ordering, and wakeups.
use std::collections::HashMap;
use std::sync::{Arc, Mutex, Weak};

use rustman_application::domain::{ExecutionId, RequestId};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::GuiIntent;

pub(crate) const COMMAND_CAPACITY: usize = 64;
type Slot = Arc<Mutex<Option<GuiIntent>>>;
type WeakSlot = Weak<Mutex<Option<GuiIntent>>>;

#[cfg(feature = "acceptance")]
#[path = "admission/acceptance.rs"]
mod acceptance;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AdmissionError {
    Full,
    Closed,
}

impl AdmissionError {
    pub(crate) fn message(self) -> &'static str {
        match self {
            Self::Full => {
                "Rustman backend is busy. This change was not queued; retry before saving."
            }
            Self::Closed => "Rustman backend is unavailable. This change was not queued.",
        }
    }
}

#[derive(Clone, Default)]
pub(crate) struct CommandControls {
    oauth: Arc<Mutex<Option<(ExecutionId, CancellationToken)>>>,
    runner: Arc<Mutex<Option<(ExecutionId, CancellationToken)>>>,
    #[cfg(feature = "acceptance")]
    faults: acceptance::FaultControls,
    shutdown: CancellationToken,
    http: Arc<Mutex<HashMap<RequestId, (ExecutionId, CancellationToken)>>>,
    websocket: Arc<Mutex<HashMap<RequestId, (ExecutionId, CancellationToken)>>>,
}

impl CommandControls {
    pub(crate) fn register_oauth(&self, id: ExecutionId, token: CancellationToken) {
        *self.oauth.lock().unwrap() = Some((id, token));
    }
    pub(crate) fn finish_oauth(&self, id: ExecutionId) {
        let mut active = self.oauth.lock().unwrap();
        if active.as_ref().is_some_and(|(run, _)| *run == id) {
            *active = None;
        }
    }
    fn cancel_oauth(&self, id: ExecutionId) -> bool {
        let active = self.oauth.lock().unwrap();
        if let Some((run, token)) = active.as_ref().filter(|(run, _)| *run == id) {
            let _ = run;
            token.cancel();
            true
        } else {
            false
        }
    }
    pub(crate) fn register_runner(&self, id: ExecutionId, token: CancellationToken) {
        *self.runner.lock().unwrap() = Some((id, token));
    }
    pub(crate) fn finish_runner(&self, id: ExecutionId) {
        let mut active = self.runner.lock().unwrap();
        if active.as_ref().is_some_and(|(run, _)| *run == id) {
            *active = None;
        }
    }
    fn cancel_runner(&self, id: ExecutionId) -> bool {
        let active = self.runner.lock().unwrap();
        if let Some((run, token)) = active.as_ref().filter(|(run, _)| *run == id) {
            let _ = run;
            token.cancel();
            true
        } else {
            false
        }
    }
    pub(crate) fn shutdown(&self) -> CancellationToken {
        self.shutdown.clone()
    }

    pub(crate) fn register_http(
        &self,
        id: RequestId,
        execution: ExecutionId,
        token: CancellationToken,
    ) {
        self.http.lock().unwrap().insert(id, (execution, token));
    }

    pub(crate) fn finish_http(&self, id: RequestId, execution: ExecutionId) {
        let mut http = self.http.lock().unwrap();
        if http
            .get(&id)
            .is_some_and(|(active, _)| *active == execution)
        {
            http.remove(&id);
        }
    }

    fn cancel_http(&self, id: RequestId) -> bool {
        let http = self.http.lock().unwrap();
        let Some((_, token)) = http.get(&id) else {
            return false;
        };
        token.cancel();
        true
    }

    pub(crate) fn register_websocket(
        &self,
        id: RequestId,
        execution: ExecutionId,
        stop: CancellationToken,
    ) {
        self.websocket.lock().unwrap().insert(id, (execution, stop));
    }

    pub(crate) fn finish_websocket(&self, id: RequestId, execution: ExecutionId) {
        let mut sessions = self.websocket.lock().unwrap();
        if sessions
            .get(&id)
            .is_some_and(|(active, _)| *active == execution)
        {
            sessions.remove(&id);
        }
    }

    fn disconnect_websocket(&self, id: RequestId) -> bool {
        let sessions = self.websocket.lock().unwrap();
        let Some((_, stop)) = sessions.get(&id) else {
            return false;
        };
        stop.cancel();
        true
    }

    fn close(&self) {
        if let Some((_, token)) = self.oauth.lock().unwrap().take() {
            token.cancel();
        }
        if let Some((_, token)) = self.runner.lock().unwrap().take() {
            token.cancel();
        }
        #[cfg(feature = "acceptance")]
        self.faults.release();
        for (_, (_, token)) in self.http.lock().unwrap().drain() {
            token.cancel();
        }
        for (_, (_, token)) in self.websocket.lock().unwrap().drain() {
            token.cancel();
        }
    }
}

#[derive(Clone)]
pub(crate) struct GuiIntentSender {
    sender: mpsc::Sender<Slot>,
    tail: Arc<Mutex<WeakSlot>>,
    controls: CommandControls,
}

pub(crate) struct GuiIntentReceiver {
    receiver: mpsc::Receiver<Slot>,
    controls: CommandControls,
}

pub(crate) fn intent_channel() -> (GuiIntentSender, GuiIntentReceiver) {
    channel(COMMAND_CAPACITY)
}

fn channel(capacity: usize) -> (GuiIntentSender, GuiIntentReceiver) {
    let (sender, receiver) = mpsc::channel(capacity);
    let controls = CommandControls::default();
    (
        GuiIntentSender {
            sender,
            tail: Arc::default(),
            controls: controls.clone(),
        },
        GuiIntentReceiver { receiver, controls },
    )
}

impl GuiIntentSender {
    pub(crate) fn cancel_runner(&self, id: ExecutionId) -> bool {
        self.controls.cancel_runner(id)
    }
    pub(crate) fn send(&self, intent: GuiIntent) -> Result<(), AdmissionError> {
        self.send_batch([intent])
    }

    pub(crate) fn send_batch(
        &self,
        intents: impl IntoIterator<Item = GuiIntent>,
    ) -> Result<(), AdmissionError> {
        let mut intents = intents
            .into_iter()
            .take(COMMAND_CAPACITY + 1)
            .collect::<Vec<_>>();
        self.try_send_batch(&mut intents)
    }

    // Rejected payloads stay with the caller; successful admission avoids cloning editors.
    pub(crate) fn try_send_batch(
        &self,
        intents: &mut Vec<GuiIntent>,
    ) -> Result<(), AdmissionError> {
        if self.is_closed() {
            return Err(AdmissionError::Closed);
        }
        if matches!(intents.as_slice(), [GuiIntent::ForceQuit]) {
            self.controls.shutdown.cancel();
            intents.clear();
            return Ok(());
        }
        // Serialize producers only while reserving/sending. No guard crosses an await.
        let mut tail = self.tail.lock().unwrap();
        if intents.len() == 1 {
            if let Some(slot) = tail.upgrade() {
                let mut previous = slot.lock().unwrap();
                if previous
                    .as_ref()
                    .is_some_and(|old| replaces(old, &intents[0]))
                {
                    *previous = intents.pop();
                    return Ok(());
                }
            }
        }
        let permits = self
            .sender
            .try_reserve_many(intents.len())
            .map_err(|error| {
                *tail = Weak::new();
                match error {
                    mpsc::error::TrySendError::Full(_) => AdmissionError::Full,
                    mpsc::error::TrySendError::Closed(_) => AdmissionError::Closed,
                }
            })?;
        for (permit, intent) in permits.zip(intents.drain(..)) {
            let slot = Arc::new(Mutex::new(Some(intent)));
            *tail = Arc::downgrade(&slot);
            permit.send(slot);
        }
        Ok(())
    }

    pub(crate) fn oauth_is_pending(&self,id:ExecutionId)->bool {
        self.controls.oauth.lock().is_ok_and(|active|active.as_ref().is_some_and(|(current,token)|*current==id && !token.is_cancelled()))
    }
    pub(crate) fn cancel_oauth(&self, id: ExecutionId) -> bool {
        self.controls.cancel_oauth(id)
    }

    pub(crate) fn cancel_http(&self, request_id: &str) -> bool {
        request_id
            .parse()
            .ok()
            .is_some_and(|id| self.controls.cancel_http(id))
    }

    pub(crate) fn disconnect_websocket(&self, request_id: &str) -> bool {
        request_id
            .parse()
            .ok()
            .is_some_and(|id| self.controls.disconnect_websocket(id))
    }

    pub(crate) fn is_closed(&self) -> bool {
        self.sender.is_closed()
    }
}

impl GuiIntentReceiver {
    pub(crate) async fn recv(&mut self) -> Option<GuiIntent> {
        let slot = self.receiver.recv().await?;
        let intent = slot.lock().unwrap().take();
        intent
    }

    pub(crate) fn controls(&self) -> CommandControls {
        self.controls.clone()
    }
}

impl Drop for GuiIntentReceiver {
    fn drop(&mut self) {
        self.controls.close();
    }
}

fn replaces(previous: &GuiIntent, next: &GuiIntent) -> bool {
    use GuiIntent::*;
    // Only full replacements, never delta mutations or changes across an action barrier.
    match (previous, next) {
        (BrowseHistory { .. }, BrowseHistory { .. }) => true,
        (SetAuthoredRequestRows { request_id: a, table: x, .. }, SetAuthoredRequestRows { request_id: b, table: y, .. }) => a == b && x == y,
        (SetAuthoredGraphqlRequest { request_id: a, .. }, SetAuthoredGraphqlRequest { request_id: b, .. }) => a == b,
        (SetRequestName { request_id: a, .. }, SetRequestName { request_id: b, .. })
        | (SetRequestUrl { request_id: a, .. }, SetRequestUrl { request_id: b, .. })
        | (SetRequestMethod { request_id: a, .. }, SetRequestMethod { request_id: b, .. })
        | (SetRequestVariables { request_id: a, .. }, SetRequestVariables { request_id: b, .. })
        | (SetRequestBody { request_id: a, .. }, SetRequestBody { request_id: b, .. })
        | (SetRequestAuth { request_id: a, .. }, SetRequestAuth { request_id: b, .. })
        | (
            SetRequestPreRequestScript { request_id: a, .. },
            SetRequestPreRequestScript { request_id: b, .. },
        )
        | (
            SetRequestPostRequestScript { request_id: a, .. },
            SetRequestPostRequestScript { request_id: b, .. },
        )
        | (SetSseRequest { request_id: a, .. }, SetSseRequest { request_id: b, .. })
        | (SetSocketIoRequest { request_id: a, .. }, SetSocketIoRequest { request_id: b, .. })
        | (SetMqttRequest { request_id: a, .. }, SetMqttRequest { request_id: b, .. })
        | (SetMqttPayload { request_id: a, .. }, SetMqttPayload { request_id: b, .. })
        | (SetSocketIoPayload { request_id: a, .. }, SetSocketIoPayload { request_id: b, .. })
        | (SetWsPayload { request_id: a, .. }, SetWsPayload { request_id: b, .. }) => {
            a == b
        }
        _ => false,
    }
}
