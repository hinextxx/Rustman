//! Private admission and drain shared by independently owned one-shot capabilities.
use rustman_protocol_api::redis::{MAX_REDIS_SESSIONS, RedisError};
use std::{future::Future, sync::Mutex};
use tokio::sync::oneshot;
use tokio_util::{sync::CancellationToken, task::TaskTracker};

#[derive(Default)]
pub(super) struct OperationOwner {
    stop: CancellationToken,
    tasks: TaskTracker,
    admission: Mutex<()>,
}

impl Drop for OperationOwner {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}

impl OperationOwner {
    pub(super) fn is_closed(&self) -> bool {
        self.stop.is_cancelled()
    }

    pub(super) async fn run<T, F, Fut>(
        &self,
        cancellation: CancellationToken,
        operation: F,
    ) -> Result<T, RedisError>
    where
        T: Send + 'static,
        F: FnOnce(CancellationToken) -> Fut + Send + 'static,
        Fut: Future<Output = Result<T, RedisError>> + Send + 'static,
    {
        if cancellation.is_cancelled() {
            return Err(RedisError::Cancelled);
        }
        let admission = {
            let _lock = self
                .admission
                .lock()
                .map_err(|_| RedisError::CleanupUnconfirmed)?;
            if self.is_closed() {
                return Err(RedisError::Closed);
            }
            if self.tasks.len() >= MAX_REDIS_SESSIONS {
                return Err(RedisError::Busy);
            }
            self.tasks.token()
        };
        let attempt = cancellation.child_token();
        let guard = attempt.clone().drop_guard();
        let stop = self.stop.clone();
        let (send, receive) = oneshot::channel();
        tokio::spawn(async move {
            // Do not retain the owner: its final drop must still cancel admitted work.
            let _admission = admission;
            let work = operation(attempt.clone());
            tokio::pin!(work);
            let result = tokio::select! {
                biased;
                _=stop.cancelled()=>{ attempt.cancel(); work.await },
                result=&mut work=>result,
            };
            let _ = send.send(result);
        });
        let result = receive.await.map_err(|_| RedisError::CleanupUnconfirmed)?;
        guard.disarm();
        result
    }

    pub(super) async fn shutdown(&self) -> Result<(), RedisError> {
        {
            let _lock = self
                .admission
                .lock()
                .map_err(|_| RedisError::CleanupUnconfirmed)?;
            self.stop.cancel();
            self.tasks.close();
        }
        self.tasks.wait().await;
        Ok(())
    }
}
