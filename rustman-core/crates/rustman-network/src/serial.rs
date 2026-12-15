//! One task owns each device. No framing, implicit line endings or OS drain on send.
use async_trait::async_trait;
use rustman_protocol_api::*;
use std::{collections::HashMap, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    sync::{mpsc, oneshot},
};
use tokio_util::{sync::CancellationToken, task::AbortOnDropHandle};

struct Write {
    payload: Vec<u8>,
    reply: oneshot::Sender<Result<(), ProtocolError>>,
}
struct Session {
    writes: mpsc::Sender<Write>,
    stop: CancellationToken,
    task: AbortOnDropHandle<()>,
}
impl Drop for Session {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}
#[derive(Default)]
pub struct SerialAdapter {
    sessions: HashMap<SessionId, Session>,
}
fn transport(e: impl std::fmt::Display) -> ProtocolError {
    ProtocolError::Transport(e.to_string())
}

#[async_trait]
impl ProtocolAdapter for SerialAdapter {
    fn kind(&self) -> ProtocolKind {
        ProtocolKind::Serial
    }
    fn validate_config(&self, config: &ProtocolConfig) -> Result<(), ProtocolError> {
        match config {
            ProtocolConfig::Serial(c) => c.validate(),
            _ => Err(ProtocolError::InvalidConfiguration(
                "Serial configuration required".into(),
            )),
        }
    }
    fn validate_operation(&self, op: &ProtocolOperation) -> Result<(), ProtocolError> {
        match op {
            ProtocolOperation::SerialSend { payload }
                if !payload.is_empty() && payload.len() <= MAX_SERIAL_SEND_BYTES =>
            {
                Ok(())
            }
            _ => Err(ProtocolError::InvalidConfiguration(
                "Serial send requires 1-65536 bytes".into(),
            )),
        }
    }
    async fn connect(
        &mut self,
        id: SessionId,
        config: ProtocolConfig,
        events: mpsc::Sender<ProtocolEvent>,
    ) -> Result<(), ProtocolError> {
        self.validate_config(&config)?;
        if self.sessions.contains_key(&id) {
            return Err(ProtocolError::SessionAlreadyExists(id.as_str().into()));
        }
        let ProtocolConfig::Serial(config) = config else {
            unreachable!()
        };
        let mut stream = rustman_serial::open(&config.port).map_err(transport)?;
        let (writes, mut receive) = mpsc::channel::<Write>(1);
        let stop = CancellationToken::new();
        let cancelled = stop.clone();
        let event_id = id.clone();
        let sender = events.clone();
        let (ready, start) = oneshot::channel();
        let task = AbortOnDropHandle::new(tokio::spawn(async move {
            if start.await.is_err() {
                return;
            }
            let mut bytes = vec![0; 4096];
            let work = async {
                loop {
                    tokio::select! {
                        biased;
                        _ = sender.closed() => return Ok(()),
                        write = receive.recv() => {
                            let Some(write) = write else { return Ok(()); };
                            let result = tokio::time::timeout(Duration::from_millis(config.timeout_ms.into()), stream.write_all(&write.payload)).await
                                .map_err(|_| transport("Serial send timed out; port closed, some bytes may have been sent"))?
                                .map_err(transport);
                            if let Err(e) = &result { let message = e.user_message(); let _ = write.reply.send(result); return Err(transport(message)); }
                            if write.reply.send(result).is_err() { return Ok(()); }
                        }
                        result = stream.read(&mut bytes) => {
                            let count = result.map_err(transport)?;
                            if count == 0 { return Ok(()); }
                            sender.try_send(ProtocolEvent::MessageReceived {
                                session_id: event_id.clone(), kind: ProtocolKind::Serial,
                                destination: config.port.device.clone(), payload: bytes[..count].to_vec()
                            }).map_err(|_| transport("Serial receive consumer is unavailable or full; port closed"))?;
                        }
                    }
                }
            };
            let result = tokio::select! { biased; _ = cancelled.cancelled() => Ok(()), result = work => result };
            drop(stream);
            if let Err(error) = result {
                let _ = tokio::time::timeout(
                    Duration::from_millis(250),
                    sender.send(ProtocolEvent::Error {
                        session_id: Some(event_id.clone()),
                        kind: Some(ProtocolKind::Serial),
                        message: error.user_message(),
                        affects_connection: true,
                        will_retry: false,
                    }),
                )
                .await;
            }
            let _ = tokio::time::timeout(
                Duration::from_millis(250),
                sender.send(ProtocolEvent::ConnectionStateChanged {
                    session_id: event_id,
                    kind: ProtocolKind::Serial,
                    state: ConnectionState::Disconnected,
                }),
            )
            .await;
        }));
        self.sessions
            .insert(id.clone(), Session { writes, stop, task });
        events
            .send(ProtocolEvent::ConnectionStateChanged {
                session_id: id,
                kind: ProtocolKind::Serial,
                state: ConnectionState::Connected,
            })
            .await
            .map_err(|_| ProtocolError::RuntimeUnavailable)?;
        let _ = ready.send(());
        Ok(())
    }
    async fn execute(
        &mut self,
        id: &SessionId,
        operation: ProtocolOperation,
        _: mpsc::Sender<ProtocolEvent>,
    ) -> Result<(), ProtocolError> {
        self.validate_operation(&operation)?;
        let session = self
            .sessions
            .get(id)
            .ok_or_else(|| ProtocolError::SessionNotFound(id.as_str().into()))?;
        let guard = session.stop.clone().drop_guard();
        let ProtocolOperation::SerialSend { payload } = operation else {
            unreachable!()
        };
        let (reply, result) = oneshot::channel();
        session
            .writes
            .send(Write { payload, reply })
            .await
            .map_err(|_| transport("Serial port is closed"))?;
        result.await.map_err(|_| {
            transport("Serial send ended; port closed, some bytes may have been sent")
        })??;
        guard.disarm();
        Ok(())
    }
    async fn disconnect(
        &mut self,
        id: &SessionId,
        _: mpsc::Sender<ProtocolEvent>,
    ) -> Result<(), ProtocolError> {
        if let Some(mut session) = self.sessions.remove(id) {
            session.stop.cancel();
            (&mut session.task).await.map_err(transport)?;
        }
        Ok(())
    }
    async fn shutdown(&mut self, events: mpsc::Sender<ProtocolEvent>) -> Result<(), ProtocolError> {
        for id in self.sessions.keys().cloned().collect::<Vec<_>>() {
            self.disconnect(&id, events.clone()).await?;
        }
        Ok(())
    }
}
