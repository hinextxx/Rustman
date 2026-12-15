//! Industrial scenario policy depends on an owned read port, not IoT implementations.
use super::{HttpRunnerExecutor, RunProtocol, RunRequest, StepCompletion, StepStatus};
use crate::{catalog::Versioned, environment::TemplateContext};
use rustman_domain::{
    catalog::Environment,
    request::{IndustrialInput, OpcUaDefinition, ProtocolDefinition},
    scenario::StepAction,
};
use std::sync::Arc;
use tokio_util::sync::CancellationToken;
#[derive(Clone, Copy)]
pub enum ReadFailure {
    Invalid,
    Unavailable,
    Transport,
    TimedOut,
    Canceled,
    ReadbackMismatch,
}
#[async_trait::async_trait]
pub trait IndustrialReadPort: Send + Sync {
    async fn write_readback(
        &self,
        input: rustman_domain::request::IndustrialDefinition,
        value: String,
        cancel: CancellationToken,
    ) -> Result<Vec<u8>, ReadFailure>;

    async fn read(
        &self,
        input: IndustrialInput,
        cancel: CancellationToken,
    ) -> Result<Vec<u8>, ReadFailure>;
    async fn observe(
        &self,
        input: OpcUaDefinition,
        observations: u16,
        output: tokio::sync::mpsc::Sender<Vec<u8>>,
        cancel: CancellationToken,
    ) -> Result<(), ReadFailure>;
    async fn finish_step(&self) -> Result<(), &'static str>;
}
pub struct IndustrialRunner(Arc<dyn IndustrialReadPort>);
impl IndustrialRunner {
    pub fn new(port: Arc<dyn IndustrialReadPort>) -> Self {
        Self(port)
    }
    pub async fn finish_step(&self) -> Result<(), &'static str> {
        self.0.finish_step().await
    }
    pub async fn execute(
        &self,
        action: &StepAction,
        request: &RunRequest,
        environment: Option<Versioned<Environment>>,
        http: &HttpRunnerExecutor,
        cancel: CancellationToken,
    ) -> StepCompletion {
        let mut result = StepCompletion::failed(
            RunProtocol::Industrial,
            "Industrial read preparation failed",
        );
        result.failure_stage = super::diagnostics::FailureStage::Preparation;
        let request = match super::rules::resolve_variables(request, &environment) {
            Ok(v) => v,
            Err(e) => {
                result.detail = e;
                return result;
            }
        };
        let ProtocolDefinition::Industrial(input) = &request.definition.protocol else {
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
        let fields = match &mut input {
            IndustrialInput::Modbus(v) => vec![
                if v.transport == rustman_domain::request::industrial::ModbusTransport::Rtu { &mut v.serial.device } else { &mut v.host },
                &mut v.point.target,
                &mut v.point.scale,
                &mut v.point.offset,
            ],
            IndustrialInput::Plc(v) => {
                let mut fields = vec![&mut v.host, &mut v.target];
                fields.extend(v.options.values_mut());
                fields
            }
            IndustrialInput::OpcUa(v) => {
                let mut fields = vec![&mut v.host, &mut v.endpoint_path, &mut v.security.pki_dir, &mut v.security.certificate_path, &mut v.security.private_key_path];
                fields.extend(v.nodes.iter_mut());
                fields
            }
        };
        for value in fields {
            let Ok(resolved) = context.resolve(value) else {
                return result;
            };
            *value = resolved;
        }
        if input.validate().is_err() {
            return result;
        }
        if let StepAction::OpcUaNotifications { observations } = action {
            let IndustrialInput::OpcUa(input) = input else {
                return result;
            };
            return self
                .observe(input, *observations, &request.rules, cancel)
                .await;
        }
        if let StepAction::ModbusWriteReadback { value } = action {
            let IndustrialInput::Modbus(input) = input else {
                return result;
            };
            match self.0.write_readback(input, value.clone(), cancel).await {
                Ok(body) => {
                    result.status = StepStatus::Passed;
                    result.detail="Write acknowledged and raw readback matched; physical actuation is not verified";
                    super::rules::apply_bytes(&mut result, &body, &request.rules);
                    if result.status != StepStatus::Passed {
                        result.detail =
                            "Write/readback completed but business checks failed; no rollback";
                    }
                }
                Err(error) => {
                    apply_failure(&mut result, error);
                    if !matches!(
                        error,
                        ReadFailure::Invalid
                            | ReadFailure::Unavailable
                            | ReadFailure::ReadbackMismatch
                    ) {
                        result.detail =
                            "Write outcome uncertain or readback failed; no replay or rollback";
                    }
                }
            }
            return result;
        }
        match self.0.read(input, cancel).await {
            Ok(body) if body.len() <= 1024 * 1024 => {
                result.status = StepStatus::Passed;
                result.detail = "Industrial read completed; no writes performed";
                super::rules::apply_bytes(&mut result, &body, &request.rules);
            }
            Ok(_) => result.detail = "Industrial read exceeds 1 MiB",
            Err(error) => apply_failure(&mut result, error),
        }
        result
    }
}

fn apply_failure(result: &mut StepCompletion, error: ReadFailure) {
    use super::diagnostics::FailureStage;
    result.failure_stage = match error {
        ReadFailure::Invalid => FailureStage::Preparation,
        ReadFailure::Transport | ReadFailure::Unavailable => FailureStage::Transport,
        ReadFailure::TimedOut => FailureStage::Deadline,
        ReadFailure::Canceled => FailureStage::Canceled,
        ReadFailure::ReadbackMismatch => FailureStage::Protocol,
    };
    result.status = StepStatus::Failed;
    result.extracted.clear();
    match error {
        ReadFailure::ReadbackMismatch => {
            result.detail = "Write acknowledged but raw readback differs; no replay or rollback"
        }
        ReadFailure::Invalid => {
            result.detail = "Invalid or incomplete industrial value/configuration"
        }
        ReadFailure::Unavailable => result.detail = "Industrial worker unavailable",
        ReadFailure::Transport => result.detail = "Industrial operation failed; no retry performed",
        ReadFailure::TimedOut => {
            result.status = StepStatus::TimedOut;
            result.detail = "Industrial operation timed out";
        }
        ReadFailure::Canceled => {
            result.status = StepStatus::Canceled;
            result.detail = "Industrial operation canceled";
        }
    }
}
impl IndustrialRunner {
    async fn observe(
        &self,
        input: OpcUaDefinition,
        observations: u16,
        rules: &rustman_domain::runner_rules::StepRules,
        cancel: CancellationToken,
    ) -> StepCompletion {
        let mut prefix = super::finite_streams::Prefix::new(RunProtocol::Industrial, observations);
        if !(1..=100).contains(&observations) {
            return prefix.result;
        }
        let (send, mut receive) = tokio::sync::mpsc::channel(2);
        let driver = self.0.observe(input, observations, send, cancel.clone());
        tokio::pin!(driver);
        let mut finished = false;
        loop {
            tokio::select! {
                biased;
                () = cancel.cancelled() => {
                    apply_failure(&mut prefix.result,ReadFailure::Canceled);
                    return prefix.result;
                },
                message = receive.recv() => match message {
                    Some(body) => {
                        if prefix.accept(&body,rules) {
                            if prefix.result.status != StepStatus::Passed { return prefix.result; }
                            if !finished {
                                if let Err(error) = driver.await {
                                    apply_failure(&mut prefix.result,error);
                                    return prefix.result;
                                }
                            }
                            prefix.result.detail = "Fresh OPC UA notification snapshots passed; subscription closed";
                            return prefix.result;
                        }
                    },
                    None => return prefix.incomplete("OPC UA snapshot stream ended before the requested count"),
                },
                result = &mut driver, if !finished => {
                    finished = true;
                    if let Err(error) = result {
                        apply_failure(&mut prefix.result,error);
                        return prefix.result;
                    }
                },
            }
        }
    }
}
