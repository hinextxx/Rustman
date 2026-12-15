//! Dedicated service process owner; no client configuration or protocol stack.
use rustman_iot_api::{
    snmp::service::{SnmpAgentPoint, SnmpAgentStart, SnmpAgentValue},
    BackendCommand, BackendResult, SimulatorInfo,
};
use rustman_iot_client::ChildBackendClient;
use std::{path::PathBuf, time::Duration};
use tokio::sync::{mpsc, watch};
use tokio_util::sync::CancellationToken;

pub(crate) enum Command {
    Start(SnmpAgentStart),
    Update { oid: String, value: SnmpAgentValue },
    Stop,
}
pub(crate) struct Request {
    pub id: String,
    pub command: Command,
    pub cancel: CancellationToken,
}
pub(crate) enum Outcome {
    Running {
        info: SimulatorInfo,
        points: Vec<SnmpAgentPoint>,
    },
    Stopped,
}
pub(crate) struct Event {
    pub id: String,
    pub result: Result<Outcome, String>,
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
            return Err("SNMP service owner is shutting down".into());
        }
        self.commands
            .try_send(request)
            .map_err(|_| "SNMP service is busy or unavailable".into())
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
            .map_err(|_| "SNMP service cleanup acknowledgement unavailable")?
            .clone();
        result.ok_or("SNMP service cleanup acknowledgement unavailable")?
    }
}
pub(crate) fn spawn() -> (Handle, mpsc::Receiver<Event>) {
    spawn_at(super::runtime::resolve_backend_path())
}
fn spawn_at(path: Option<PathBuf>) -> (Handle, mpsc::Receiver<Event>) {
    let (commands, rx) = mpsc::channel(2);
    let (events, received) = mpsc::channel(8);
    let (done, finished) = watch::channel(None);
    let stop = CancellationToken::new();
    let handle = Handle {
        commands,
        stop: stop.clone(),
        done: finished,
    };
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
    let mut child: Option<ChildBackendClient> = None;
    let mut info: Option<SimulatorInfo> = None;
    let mut cleanup_error = None;
    loop {
        let request = tokio::select! { biased; () = stop.cancelled() => break,
        request = requests.recv() => match request { Some(request) => request, None => break } };
        let future = async {
            match request.command {
                Command::Start(config) => {
                    if child.is_some() {
                        return Err("Stop the existing SNMP agent before starting another".into());
                    }
                    config.validate()?;
                    let client = child.insert(
                        ChildBackendClient::spawn(
                            path.as_ref().ok_or("Industrial backend unavailable")?,
                        )
                        .map_err(|e| e.to_string())?,
                    );
                    match client
                        .request(BackendCommand::StartSnmpAgent { config })
                        .await
                        .map_err(|e| e.to_string())?
                    {
                        BackendResult::SimulatorStarted(started) => info = Some(started),
                        _ => return Err("Invalid SNMP service start response".into()),
                    }
                }
                Command::Update { oid, value } => {
                    let id = info
                        .as_ref()
                        .ok_or("Start the SNMP agent first")?
                        .id
                        .clone();
                    let reply = child
                        .as_mut()
                        .ok_or("SNMP service unavailable")?
                        .request(BackendCommand::UpdateSnmpAgentValue {
                            simulator_id: id,
                            oid,
                            value,
                        })
                        .await
                        .map_err(|e| e.to_string())?;
                    if reply != BackendResult::SnmpAgentValueUpdated {
                        return Err("Unacknowledged SNMP local update; no retry".into());
                    }
                }
                Command::Stop => {
                    let id = info
                        .as_ref()
                        .ok_or("SNMP service is already stopped")?
                        .id
                        .clone();
                    let reply = child
                        .as_mut()
                        .ok_or("SNMP service unavailable")?
                        .request(BackendCommand::StopSimulator { simulator_id: id })
                        .await
                        .map_err(|e| e.to_string())?;
                    if reply != BackendResult::SimulatorStopped {
                        return Err("Unacknowledged SNMP stop".into());
                    }
                    if let Err(error) = dispose(&mut child, &mut info).await {
                        cleanup_error = Some(error.clone());
                        return Err(error);
                    }
                    return Ok(Outcome::Stopped);
                }
            }
            let info = info.clone().ok_or("SNMP service unavailable")?;
            match child
                .as_mut()
                .ok_or("SNMP service unavailable")?
                .request(BackendCommand::GetSnmpAgentPoints {
                    simulator_id: info.id.clone(),
                })
                .await
                .map_err(|e| e.to_string())?
            {
                BackendResult::SnmpAgentPoints(points) => Ok(Outcome::Running { info, points }),
                _ => Err("Invalid SNMP service value response".into()),
            }
        };
        let mut result = tokio::select! { biased;
            () = stop.cancelled() => break,
            () = request.cancel.cancelled() => Err("SNMP operation canceled; service owner retired without replay".into()),
            result = tokio::time::timeout(Duration::from_secs(8),future) => result.unwrap_or_else(|_|Err("SNMP service operation timed out; no automatic replay".into())),
        };
        if result.is_err() {
            if let Err(error) = dispose(&mut child, &mut info).await {
                cleanup_error = Some(error.clone());
                result = Err(error);
            }
        }
        tokio::select! { biased; () = stop.cancelled() => break,
        sent = events.send(Event {id:request.id,result}) => if sent.is_err() { break; } }
    }
    dispose(&mut child, &mut info).await?;
    cleanup_error.map_or(Ok(()), Err)
}
async fn dispose(
    child: &mut Option<ChildBackendClient>,
    info: &mut Option<SimulatorInfo>,
) -> Result<(), String> {
    *info = None;
    if let Some(child) = child.take() {
        child.shutdown().await.map_err(|e| e.to_string())?;
    }
    Ok(())
}
