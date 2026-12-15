//! One owned CoAP exchange per step; response codes are not HTTP statuses.
use super::{HttpRunnerExecutor, RunProtocol, RunRequest, StepCompletion, StepStatus};
use crate::{catalog::Versioned, coap::CoapService, environment::TemplateContext};
use rustman_domain::{catalog::Environment, request::ProtocolDefinition};
use std::{sync::Arc, time::Duration};
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;

pub trait CoapFactory: Send + Sync {
    fn open(&self) -> CoapService;
}
pub struct CoapRunner {
    factory: Arc<dyn CoapFactory>,
    active: Mutex<Option<CoapService>>,
}
impl CoapRunner {
    pub fn new(factory: Arc<dyn CoapFactory>) -> Self {
        Self {
            factory,
            active: Mutex::new(None),
        }
    }
    pub async fn finish_step(&self) -> Result<(), &'static str> {
        if let Some(service) = self.active.lock().await.take() {
            tokio::time::timeout(Duration::from_secs(5), service.shutdown())
                .await
                .map_err(|_| "CoAP local shutdown was not acknowledged")?;
        }
        Ok(())
    }
    pub async fn execute(
        &self,
        code: &str,
        request: &RunRequest,
        environment: Option<Versioned<Environment>>,
        http: &HttpRunnerExecutor,
        cancel: CancellationToken,
    ) -> StepCompletion {
        let mut result = StepCompletion::failed(RunProtocol::Coap, "CoAP preparation failed");
        let request = match super::rules::resolve_variables(request, &environment) {
            Ok(v) => v,
            Err(reason) => {
                result.detail = reason;
                return result;
            }
        };
        let ProtocolDefinition::Coap(input) = &request.definition.protocol else {
            return result;
        };
        let context = TemplateContext::capture(
            environment
                .as_ref()
                .into_iter()
                .flat_map(|e| e.value.entries.iter())
                .filter(|e| e.enabled)
                .map(|e| (e.key.as_str(), e.value.as_str())),
            (http.dynamic)(),
        )
        .with_precedence(
            request
                .definition
                .variables
                .iter()
                .filter(|e| e.enabled)
                .map(|e| (e.key.as_str(), e.value.as_str())),
        );
        let mut input = input.clone();
        let Ok(url) = context.resolve(&input.url) else {
            return result;
        };
        input.url = url;
        // Binary payloads remain bytes. Text payloads can bind run-local inputs.
        if let Ok(text) = std::str::from_utf8(&input.payload) {
            let Ok(text) = context.resolve(text) else {
                return result;
            };
            input.payload = text.into_bytes();
        }
        if rustman_protocol_api::coap::validate_request(&input).is_err() {
            return result;
        }
        let service = self.factory.open();
        let mut active = self.active.lock().await;
        if active.is_some() {
            result.detail = "Previous CoAP step is not closed";
            return result;
        }
        *active = Some(service.clone());
        drop(active);
        let stop = cancel.child_token();
        let _guard = stop.clone().drop_guard();
        let deadline = Duration::from_millis(input.timeout_ms);
        let response = tokio::select! {
            biased;
            () = cancel.cancelled() => { result.status = StepStatus::Canceled; result.detail = "CoAP canceled; remote outcome may be unknown"; return result; }
            () = tokio::time::sleep(deadline) => { result.status = StepStatus::TimedOut; result.detail = "CoAP deadline exceeded; remote outcome may be unknown"; return result; }
            response = service.exchange(input, stop) => response,
        };
        match response {
            Ok(reply) if reply.code == code => {
                result.status = StepStatus::Passed;
                result.detail = "CoAP reply code matched; no application replay";
                super::rules::apply_bytes(&mut result, &reply.payload, &request.rules);
            }
            Ok(_) => result.detail = "CoAP reply code did not match",
            Err(_) => result.detail = "CoAP exchange failed; remote outcome may be unknown",
        }
        result
    }
}
