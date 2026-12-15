//! Own one runtime per upstream session so detached upstream tasks cannot outlive it.
use std::future::Future;
use tokio::sync::{oneshot, Mutex};
use tokio_util::sync::CancellationToken;

pub(crate) struct Worker {
    cancel: CancellationToken,
    done: Mutex<Option<oneshot::Receiver<()>>>,
}

impl Worker {
    pub(crate) fn spawn<F: Future<Output = ()> + Send + 'static>(run: F) -> Result<Self, String> {
        let cancel = CancellationToken::new();
        let stop = cancel.clone();
        let (tx, rx) = oneshot::channel();
        std::thread::Builder::new()
            .name("rustman-iec104".into())
            .spawn(move || {
                if let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                {
                    runtime.block_on(async {
                        tokio::select! {
                            biased;
                            () = stop.cancelled() => {},
                            () = run => {},
                        }
                    });
                    // Drop on the owning OS thread, never from the daemon's async runtime.
                    drop(runtime);
                }
                let _ = tx.send(());
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            cancel,
            done: Mutex::new(Some(rx)),
        })
    }

    pub(crate) async fn shutdown(&self) {
        self.cancel.cancel();
        if let Some(done) = self.done.lock().await.take() {
            let _ = done.await;
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}
