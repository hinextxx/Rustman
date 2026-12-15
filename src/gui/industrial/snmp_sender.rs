//! Explicit one-shot notification owner. Cancellation never retries an uncertain send.
use rustman_iot_api::{
    snmp::notification::{SnmpNotificationSend, SnmpSendOutcome},
    BackendCommand, BackendResult,
};
use rustman_iot_client::ChildBackendClient;
use std::{path::PathBuf, time::Duration};
use tokio::sync::{mpsc, watch};
use tokio_util::sync::CancellationToken;

pub(crate) struct Request {
    pub id: String,
    pub config: SnmpNotificationSend,
    pub cancel: CancellationToken,
}
pub(crate) struct Event {
    pub id: String,
    pub result: Result<SnmpSendOutcome, String>,
}
#[derive(Clone)]
pub(crate) struct Handle {
    commands: mpsc::Sender<Request>,
    stop: CancellationToken,
    done: watch::Receiver<Option<Result<(), String>>>,
}
impl Handle {
    pub(crate) fn send(&self, request: Request) -> Result<(), String> {
        if self.stop.is_cancelled() {
            return Err("Notification sender is shutting down".into());
        }
        self.commands
            .try_send(request)
            .map_err(|_| "Notification sender is busy or unavailable".into())
    }
    pub(crate) fn stop(&self) {
        self.stop.cancel();
    }
    pub(crate) async fn shutdown(&self) -> Result<(), String> {
        self.stop();
        let mut done = self.done.clone();
        let result = done
            .wait_for(Option::is_some)
            .await
            .map_err(|_| "Sender cleanup acknowledgement unavailable")?
            .clone();
        result.ok_or("Sender cleanup acknowledgement unavailable")?
    }
}
pub(crate) fn spawn() -> (Handle, mpsc::Receiver<Event>) {
    let (commands, rx) = mpsc::channel(2);
    let (events, received) = mpsc::channel(8);
    let (done, finished) = watch::channel(None);
    let stop = CancellationToken::new();
    let handle = Handle {
        commands,
        stop: stop.clone(),
        done: finished,
    };
    let path = super::runtime::resolve_backend_path();
    tokio::spawn(async move {
        let result = run(path, rx, events, stop).await;
        let _ = done.send(Some(result));
    });
    (handle, received)
}
async fn run(
    path: Option<PathBuf>,
    mut requests: mpsc::Receiver<Request>,
    events: mpsc::Sender<Event>,
    stop: CancellationToken,
) -> Result<(), String> {
    let mut cleanup_error = None;
    loop {
        let request = tokio::select! { biased; () = stop.cancelled() => break,
        request = requests.recv() => match request { Some(request) => request, None => break } };
        let mut child = None;
        let future = async {
            request.config.validate()?;
            let deadline = Duration::from_millis(request.config.target.timeout_ms + 2000);
            let client = child.insert(
                ChildBackendClient::spawn(path.as_ref().ok_or("Industrial backend unavailable")?)
                    .map_err(|e| e.to_string())?,
            );
            let reply = tokio::time::timeout(
                deadline,
                client.request(BackendCommand::SendSnmpNotification {
                    config: request.config,
                }),
            )
            .await
            .map_err(|_| "Sender deadline exceeded; delivery unknown, not replayed")?
            .map_err(|e| e.to_string())?;
            match reply {
                BackendResult::SnmpNotificationSent(outcome) => Ok(outcome),
                _ => Err("Invalid notification send response; delivery unknown".into()),
            }
        };
        let mut result = tokio::select! { biased;
            () = stop.cancelled() => Err("Sender shutting down; delivery may be unknown".into()),
            () = request.cancel.cancelled() => Err("Send canceled; delivery may be unknown. No replay.".into()),
            result = future => result,
        };
        if let Some(child) = child {
            if let Err(error) = child.shutdown().await {
                let error =
                    format!("Notification sender cleanup failed: {error}; delivery may be unknown");
                cleanup_error = Some(error.clone());
                result = Err(error);
            }
        }
        tokio::select! { biased; () = stop.cancelled() => break,
        sent = events.send(Event { id: request.id, result }) => if sent.is_err() { break; } }
    }
    cleanup_error.map_or(Ok(()), Err)
}
