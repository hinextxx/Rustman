//! One-shot application preparation replies; never persisted or rendered as diagnostics.
use rustman_application::{environment::TemplateContext, http_security::PreparedHttpSecurity};
use std::sync::{Arc, Mutex};
use tokio::sync::oneshot;

#[derive(Clone)]
pub struct SecurityPreparation {
    pub request_id: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub context: TemplateContext,
}
impl std::fmt::Debug for SecurityPreparation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SecurityPreparation")
            .finish_non_exhaustive()
    }
}
pub type SecurityResult = Result<PreparedHttpSecurity, String>;
#[derive(Clone)]
pub struct SecurityReply(Arc<Mutex<Option<oneshot::Sender<SecurityResult>>>>);
impl std::fmt::Debug for SecurityReply {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SecurityReply([one-shot])")
    }
}
impl SecurityReply {
    pub fn channel() -> (Self, oneshot::Receiver<SecurityResult>) {
        let (tx, rx) = oneshot::channel();
        (Self(Arc::new(Mutex::new(Some(tx)))), rx)
    }
    pub fn send(&self, result: SecurityResult) {
        if let Ok(mut sender) = self.0.lock() {
            if let Some(sender) = sender.take() {
                let _ = sender.send(result);
            }
        }
    }
}
