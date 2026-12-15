//! An isolated client owner keeps cancellation independent of local services.
use rustman_iot_api::{
    snmp::{SnmpCommand, SnmpConnection, SnmpReply},
    BackendCommand, BackendResult, ProtocolId, SessionId,
};
use rustman_iot_client::ChildBackendClient;
use std::{path::PathBuf, time::Duration};
use tokio::sync::{mpsc, watch};
use tokio_util::sync::CancellationToken;

pub(crate) enum Command {
    Connect(SnmpConnection),
    Read(SnmpCommand),
}
pub(crate) struct Request {
    pub id: String,
    pub command: Command,
    pub cancel: CancellationToken,
}
pub(crate) struct Event {
    pub id: String,
    pub result: Result<Option<SnmpReply>, String>,
}
#[derive(Clone)]
pub(crate) struct Handle {
    commands: mpsc::Sender<Request>,
    stop: CancellationToken,
    done: watch::Receiver<bool>,
}
impl Handle {
    pub(crate) fn send(&self, request: Request) -> Result<(), String> {
        if self.stop.is_cancelled() {
            return Err("SNMP client is shutting down".into());
        }
        self.commands
            .try_send(request)
            .map_err(|_| "SNMP client is busy or unavailable".into())
    }
    pub(crate) fn stop(&self) {
        self.stop.cancel();
    }
    pub(crate) async fn shutdown(&self) -> Result<(), String> {
        self.stop();
        let mut done = self.done.clone();
        done.wait_for(|done| *done)
            .await
            .map(|_| ())
            .map_err(|_| "SNMP shutdown acknowledgement unavailable".into())
    }
}
pub(crate) fn spawn() -> (Handle, mpsc::Receiver<Event>) {
    spawn_at(super::runtime::resolve_backend_path())
}
fn spawn_at(path: Option<PathBuf>) -> (Handle, mpsc::Receiver<Event>) {
    let (commands, rx) = mpsc::channel(2);
    let (events, received) = mpsc::channel(8);
    let (done, finished) = watch::channel(false);
    let stop = CancellationToken::new();
    let handle = Handle {
        commands,
        stop: stop.clone(),
        done: finished,
    };
    tokio::spawn(async move {
        run(path, rx, events, stop).await;
        let _ = done.send(true);
    });
    (handle, received)
}
async fn run(
    path: Option<PathBuf>,
    mut requests: mpsc::Receiver<Request>,
    events: mpsc::Sender<Event>,
    stop: CancellationToken,
) {
    let mut child: Option<ChildBackendClient> = None;
    let mut session: Option<SessionId> = None;
    let mut generation = CancellationToken::new();
    let mut timeout = Duration::from_secs(3);
    loop {
        let request = tokio::select! {
            biased;
            () = stop.cancelled() => break,
            () = generation.cancelled(), if child.is_some() => {
                dispose(&mut child, &mut session).await;
                continue;
            }
            request = requests.recv() => match request { Some(request) => request, None => break },
        };
        if request.cancel.is_cancelled() {
            continue;
        }
        let deadline = match &request.command {
            Command::Connect(config) => Duration::from_millis(config.timeout_ms + 3000),
            Command::Read(_) => timeout,
        };
        let future = async {
            match request.command {
                Command::Connect(config) => {
                    dispose(&mut child, &mut session).await;
                    let options = config.options()?;
                    timeout = Duration::from_millis(config.timeout_ms + 1000);
                    generation = request.cancel.clone();
                    let client = child.insert(
                        ChildBackendClient::spawn(
                            path.as_ref().ok_or("Industrial backend unavailable")?,
                        )
                        .map_err(|e| e.to_string())?,
                    );
                    match client
                        .request(BackendCommand::Connect {
                            protocol: ProtocolId::Snmp,
                            options,
                        })
                        .await
                        .map_err(|e| e.to_string())?
                    {
                        BackendResult::Connected { session_id } => {
                            session = Some(session_id);
                            Ok(None)
                        }
                        _ => Err("Invalid SNMP connection response".into()),
                    }
                }
                Command::Read(read) => {
                    let session_id = session.clone().ok_or("Connect to a SNMP peer first")?;
                    let client = child.as_mut().ok_or("SNMP client unavailable")?;
                    match client
                        .request(BackendCommand::Execute {
                            session_id,
                            request: read.request()?,
                        })
                        .await
                        .map_err(|e| e.to_string())?
                    {
                        BackendResult::Operation(reply) => {
                            SnmpReply::decode(&reply.value).map(Some)
                        }
                        _ => Err("Invalid SNMP reading response".into()),
                    }
                }
            }
        };
        // The IPC deadline also bounds a stalled or incompatible helper process.
        let result = tokio::select! {
            biased;
            () = stop.cancelled() => break,
            () = request.cancel.cancelled() => Err("SNMP read cancelled; reconnect required".into()),
            result = tokio::time::timeout(deadline, future) => result.unwrap_or_else(|_| Err("SNMP operation timed out; reconnect required".into())),
        };
        if result.is_err() {
            dispose(&mut child, &mut session).await;
        }
        // UI generations discard stale completions; a full UI queue cannot block shutdown.
        tokio::select! {
            biased;
            () = stop.cancelled() => break,
            result = events.send(Event { id: request.id, result }) => if result.is_err() { break; },
        }
    }
    dispose(&mut child, &mut session).await;
}
async fn dispose(child: &mut Option<ChildBackendClient>, session: &mut Option<SessionId>) {
    *session = None;
    if let Some(child) = child.take() {
        let _ = child.shutdown().await;
    }
}
