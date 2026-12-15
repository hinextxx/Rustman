//! Headless HTTP use case: scripts, preparation, transport, cancellation, and revision-aware results.

use std::sync::Arc;

use crate::script::{ScriptExecutionError, ScriptExecutor};
use crate::{
    catalog::Versioned,
    domain::{ExecutionId, RequestId, catalog::Environment, request::ProtocolDefinition},
    environment::{DynamicValues, TemplateContext},
    preparation::{
        PreparationError, PreparationOptions, PreparedRequest, prepare_request_with_options,
    },
    protocol::{
        ConnectionState, ExecutionOutcome as TransportOutcome, ProtocolCommand, ProtocolConfig,
        ProtocolEvent, SessionId,
    },
    records::RecordRevision,
    scripting::{clear_execution_scripts, run_post_request_script, run_pre_request_script},
};
use tokio_util::sync::CancellationToken;

mod response;
mod binary;
pub use binary::{BinaryDecoding, BinaryPreview, HttpBinaryBody, BINARY_PREVIEW_BYTES};
mod inspection;
pub use inspection::HttpAttemptInspection;
use crate::protocol::{ProtocolCommandPort, ProtocolEventSource};
pub use response::{HttpResponse, HttpResponseImage, response_warning};
use response::{apply_script_response, response_snapshot, response_to_script, status_response};

/// A fresh, owned HTTP transport session. Dropping it shuts down all admitted work.
pub struct HttpTransportSession {
    pub commands: Box<dyn ProtocolCommandPort>,
    pub events: Box<dyn ProtocolEventSource>,
}

impl Drop for HttpTransportSession {
    fn drop(&mut self) {
        let _ = self.commands.send(ProtocolCommand::Shutdown);
    }
}

/// Hosts compose concrete adapters; application policy only sees existing protocol ports.
pub trait HttpTransport: Send + Sync {
    fn open(&self) -> HttpTransportSession;
}

pub struct HttpExecutionRequest {
    pub request_id: RequestId,
    pub execution_id: ExecutionId,
    pub definition: crate::domain::request::RequestDefinition,
    pub environment: Option<Versioned<Environment>>,
    pub dynamic: DynamicValues,
    pub script_executor: Arc<dyn ScriptExecutor>,
    pub preparation_options: PreparationOptions,
    pub cancellation: CancellationToken,
}

pub struct HttpCompletion {
    pub diagnostic: &'static str,
    pub request_id: RequestId,
    pub execution_id: ExecutionId,
    pub response: HttpResponse,
    pub outcome: HttpOutcome,
    pub environment_update: Option<EnvironmentUpdate>,
}

pub struct EnvironmentUpdate {
    pub environment_id: crate::domain::EnvironmentId,
    pub expected_revision: RecordRevision,
    pub entries: Vec<crate::domain::catalog::EnvironmentEntry>,
}

pub enum HttpOutcome {
    Completed,
    Canceled,
    TimedOut,
    Failed(String),
}

impl HttpOutcome {
    pub fn message(&self) -> String {
        match self {
            Self::Completed => "Request completed".into(),
            Self::Canceled => "Request canceled".into(),
            Self::TimedOut => "Request timed out".into(),
            Self::Failed(message) => format!("Request failed: {message}"),
        }
    }

    pub fn error_message(&self) -> Option<String> {
        match self {
            Self::Completed | Self::Canceled => None,
            Self::TimedOut => Some("Request timed out".into()),
            Self::Failed(message) => Some(message.clone()),
        }
    }
}

pub async fn execute_http_request(
    request: HttpExecutionRequest,
    artifact_reader: &dyn crate::preparation::ArtifactReader,
    transport: &dyn HttpTransport,
) -> HttpCompletion {
    execute_http_request_with_defaults(request, artifact_reader, transport, None).await
}

pub async fn execute_http_request_with_defaults(
    request: HttpExecutionRequest,
    artifact_reader: &dyn crate::preparation::ArtifactReader,
    transport: &dyn HttpTransport,
    defaults: Option<&crate::http_defaults::HttpDefaultsPlan>,
) -> HttpCompletion {
    let HttpExecutionRequest {
        request_id,
        execution_id,
        definition,
        environment,
        dynamic,
        script_executor,
        preparation_options,
        cancellation,
    } = request;
    if cancellation.is_cancelled() {
        return script_error(
            request_id,
            execution_id,
            "CANCELED",
            ScriptExecutionError::Canceled.into(),
        );
    }
    let original_environment = environment
        .as_ref()
        .map(|value| value.value.entries.clone());
    let post_source = match &definition.protocol {
        ProtocolDefinition::Http(http) => http.scripts.after.clone(),
        _ => None,
    };
    let pre = match run_pre_request_script(
        script_executor.as_ref(),
        &definition,
        environment.as_ref().map(|value| &value.value),
        cancellation.clone(),
    )
    .await
    {
        Ok(result) => result,
        Err(error) => {
            return script_error(request_id, execution_id, "PRE-REQUEST SCRIPT ERROR", error);
        }
    };
    let mut executable_definition = pre.definition;
    clear_execution_scripts(&mut executable_definition);
    let mut execution_environment = environment.clone();
    if let (Some(environment), Some(entries)) = (
        execution_environment.as_mut(),
        pre.environment_entries.clone(),
    ) {
        environment.value.entries = entries;
    }
    let context = TemplateContext::capture(
        execution_environment
            .as_ref()
            .into_iter()
            .flat_map(|environment| environment.value.entries.iter())
            .filter(|entry| entry.enabled)
            .map(|entry| (entry.key.as_str(), entry.value.as_str())),
        dynamic,
    );
    if let Some(defaults) = defaults {
        if defaults.request != request_id {
            return preparation_error(request_id, execution_id, PreparationError::Authentication("HTTP defaults belong to another request".into()));
        }
        match defaults.apply(&executable_definition, context.clone()) {
            Ok((definition, _)) => executable_definition = definition,
            Err(error) => {
                let mut completion = preparation_error(request_id, execution_id,
                    PreparationError::Authentication(error.to_string()));
                completion.response.pre_request_console = pre.console;
                completion.environment_update = changed_environment(environment.as_ref(),
                    execution_environment.as_ref(), original_environment.as_deref());
                return completion;
            }
        }
    }
    let pretty_print = match &executable_definition.protocol {
        ProtocolDefinition::Http(http) => http.policy.pretty_print_response,
        _ => false,
    };
    let preparation = tokio::select! {
        biased;
        _ = cancellation.cancelled() => {
            let mut completion = script_error(
                request_id, execution_id, "CANCELED", ScriptExecutionError::Canceled.into(),
            );
            completion.response.pre_request_console = pre.console;
            completion.environment_update = changed_environment(
                environment.as_ref(),
                execution_environment.as_ref(),
                original_environment.as_deref(),
            );
            return completion;
        }
        result = prepare_request_with_options(
            &executable_definition, context, artifact_reader, &preparation_options,
        ) => result,
    };
    let prepared = match preparation {
        Ok(prepared) => prepared,
        Err(error) => {
            let mut completion = preparation_error(request_id, execution_id, error);
            completion.response.pre_request_console = pre.console;
            completion.environment_update = changed_environment(
                environment.as_ref(),
                execution_environment.as_ref(),
                original_environment.as_deref(),
            );
            return completion;
        }
    };
    let mut completion = execute_http(
        request_id,
        execution_id,
        prepared,
        cancellation.clone(),
        pretty_print,
        transport,
    )
    .await;
    completion.response.pre_request_console = pre.console;

    if matches!(&completion.outcome, HttpOutcome::Completed)
        && post_source
            .as_deref()
            .is_some_and(|source| !source.trim().is_empty())
    {
        if completion.response.binary.is_some() {
            let message = "Post-request scripts are not run for binary responses. Inspect or download the exact bytes explicitly.";
            completion.response.post_request_console = Some(message.into());
            completion.outcome = HttpOutcome::Failed(message.into());
            completion.diagnostic = "HTTP binary post-script unsupported";
            completion.environment_update = changed_environment(environment.as_ref(), execution_environment.as_ref(), original_environment.as_deref());
            return completion;
        }
        match run_post_request_script(
            script_executor.as_ref(),
            post_source.as_deref(),
            response_to_script(&completion.response),
            execution_environment
                .as_ref()
                .map(|environment| &environment.value),
            cancellation,
        )
        .await
        {
            Ok(post) => {
                apply_script_response(&mut completion.response, post.response);
                completion.response.post_request_console = post.console;
                completion.response.test_results = post.tests;
                if let (Some(environment), Some(entries)) =
                    (execution_environment.as_mut(), post.environment_entries)
                {
                    environment.value.entries = entries;
                }
            }
            Err(error) => {
                completion.response.post_request_console = Some(match &error {
                    crate::scripting::ScriptApplicationError::Execution(error)
                        if error.is_timeout() => error.safe_message().into(),
                    _ => error.to_string(),
                });
                let failure =
                    script_error(request_id, execution_id, "POST-REQUEST SCRIPT ERROR", error);
                completion.diagnostic = failure.diagnostic;
                completion.outcome = failure.outcome;
            }
        }
    }
    completion.environment_update = changed_environment(
        environment.as_ref(),
        execution_environment.as_ref(),
        original_environment.as_deref(),
    );
    completion
}

pub(crate) async fn execute_http(
    request_id: RequestId,
    execution_id: ExecutionId,
    prepared: PreparedRequest,
    cancellation: CancellationToken,
    pretty_print: bool,
    transport: &dyn HttpTransport,
) -> HttpCompletion {
    let mut inspection = HttpAttemptInspection::capture(request_id, execution_id, &prepared);
    let mut completion = execute_prepared_http(request_id, execution_id, prepared, cancellation,
        pretty_print, transport, &mut inspection).await;
    completion.response.attempt = inspection;
    completion
}

async fn execute_prepared_http(
    request_id: RequestId,
    execution_id: ExecutionId,
    prepared: PreparedRequest,
    cancellation: CancellationToken,
    pretty_print: bool,
    transport: &dyn HttpTransport,
    inspection: &mut Option<HttpAttemptInspection>,
) -> HttpCompletion {
    if !matches!(&prepared.config, ProtocolConfig::Http(_)) {
        return failed(
            request_id,
            execution_id,
            "Only HTTP requests use the REST execution path".into(),
        );
    }
    let mut transport = transport.open();
    let session_id = match SessionId::new(format!("http-{execution_id}")) {
        Ok(id) => id,
        Err(error) => return failed(request_id, execution_id, error.user_message()),
    };
    if let Err(error) = transport.commands.send(ProtocolCommand::Connect {
        session_id: session_id.clone(),
        config: prepared.config,
    }) {
        return failed(request_id, execution_id, error.user_message());
    }
    let mut operation = Some(prepared.operation);
    let mut response = None;
    loop {
        tokio::select! {
            biased;
            _ = cancellation.cancelled() => {
                if operation.is_none() {
                    let _ = transport.commands.send(ProtocolCommand::CancelOperation {
                        session_id: session_id.clone(),
                        execution_id,
                    });
                }
                return HttpCompletion {
        diagnostic: "HTTP transport failed",
                    request_id,
                    execution_id,
                    response: status_response("CANCELED", "Request canceled"),
                    outcome: HttpOutcome::Canceled,
                    environment_update: None,
                };
            }
            event = transport.events.recv() => {
                let Some(mut event) = event else {
                    return failed(request_id, execution_id, "Native HTTP event stream closed".into());
                };
                if event.execution_id().is_some_and(|id| id != execution_id)
                    || event.session_id_mut().is_some_and(|id| *id != session_id)
                {
                    continue;
                }
                match event {
                    ProtocolEvent::ConnectionStateChanged {
                        state: ConnectionState::Connected,
                        ..
                    } => {
                        let Some(operation) = operation.take() else { continue };
                        if let Err(error) = transport.commands.send(ProtocolCommand::Execute {
                            session_id: session_id.clone(),
                            execution_id,
                            operation,
                        }) {
                            return failed(request_id, execution_id, error.user_message());
                        }
                        if let Some(inspection) = inspection { inspection.transport_admitted = true; }
                    }
                    ProtocolEvent::ExecutionEvent { event, .. } => {
                        if let ProtocolEvent::ResponseReceived {
                            status_code,
                            status_text,
                            headers,
                            body,
                            duration_ms,
                            ..
                        } = *event
                        {
                            response = Some(response_snapshot(
                                status_code,
                                &status_text,
                                headers,
                                body,
                                duration_ms,
                                pretty_print,
                            ));
                        }
                    }
                    ProtocolEvent::ExecutionFinished { outcome, .. } => {
                                return match outcome {
                            TransportOutcome::Completed => match response {
                                Some(response) => HttpCompletion {
                                    diagnostic: "HTTP response status or assertions failed",
                                    request_id,
                                    execution_id,
                                    response,
                                    outcome: HttpOutcome::Completed,
                                    environment_update: None,
                                },
                                None => failed(
                                    request_id,
                                    execution_id,
                                    "Native HTTP response was missing".into(),
                                ),
                            },
                            TransportOutcome::Canceled => HttpCompletion {
        diagnostic: "HTTP transport failed",
                                request_id,
                                execution_id,
                                response: status_response("CANCELED", "Request canceled"),
                                outcome: HttpOutcome::Canceled,
                                environment_update: None,
                            },
                            TransportOutcome::Failed(message) if is_timeout_error(&message) => {
                                HttpCompletion {
        diagnostic: "HTTP transport failed",
                                    request_id,
                                    execution_id,
                                    response: status_response("TIMEOUT", &message),
                                    outcome: HttpOutcome::TimedOut,
                                    environment_update: None,
                                }
                            }
                            TransportOutcome::Failed(message) => {
                                failed(request_id, execution_id, message)
                            }
                        };
                    }
                    ProtocolEvent::Error {
                        message,
                        affects_connection: true,
                        will_retry: false,
                        ..
                    } => return failed(request_id, execution_id, message),
                    _ => {}
                }
            }
        }
    }
}

fn failed(request_id: RequestId, execution_id: ExecutionId, message: String) -> HttpCompletion {
    HttpCompletion {
        diagnostic: "HTTP transport failed",
        request_id,
        execution_id,
        response: status_response("REQUEST FAILED", &message),
        outcome: HttpOutcome::Failed(message),
        environment_update: None,
    }
}

fn script_error(
    request_id: RequestId,
    execution_id: ExecutionId,
    status: &str,
    error: crate::scripting::ScriptApplicationError,
) -> HttpCompletion {
    let diagnostic = match &error {
        crate::scripting::ScriptApplicationError::Execution(error) => error.safe_message(),
        _ => "Script output validation failed",
    };
    let mut completion = match error {
        crate::scripting::ScriptApplicationError::Execution(ScriptExecutionError::Canceled) => {
            HttpCompletion {
                diagnostic: "HTTP transport failed",
                request_id,
                execution_id,
                response: status_response("CANCELED", "Request canceled"),
                outcome: HttpOutcome::Canceled,
                environment_update: None,
            }
        }
        crate::scripting::ScriptApplicationError::Execution(ref error) if error.is_timeout() => {
            HttpCompletion {
                diagnostic: "HTTP transport failed",
                request_id,
                execution_id,
                response: status_response("SCRIPT TIMEOUT", diagnostic),
                outcome: HttpOutcome::TimedOut,
                environment_update: None,
            }
        }
        error => HttpCompletion {
            diagnostic: "HTTP transport failed",
            request_id,
            execution_id,
            response: status_response(status, &error.to_string()),
            outcome: HttpOutcome::Failed(format!("{status}: {error}")),
            environment_update: None,
        },
    };
    completion.diagnostic = diagnostic;
    completion
}

fn preparation_error(
    request_id: RequestId,
    execution_id: ExecutionId,
    error: PreparationError,
) -> HttpCompletion {
    let status = match error {
        PreparationError::Authentication(_) => "AUTHENTICATION ERROR",
        PreparationError::Tls(_) => "TLS PROFILE ERROR",
        PreparationError::InvalidUrl(_) => "INVALID URL",
        PreparationError::Template(_) => "TEMPLATE ERROR",
        PreparationError::ScriptsUnavailable => "SCRIPT WORKER REQUIRED",
        PreparationError::ArtifactServiceUnavailable | PreparationError::Artifact(_) => {
            "ARTIFACT ERROR"
        }
        PreparationError::BodyLimit => "BODY TOO LARGE",
        PreparationError::InvalidMultipartFileName => "INVALID MULTIPART FILENAME",
        PreparationError::ProxyUnavailable => "PROXY NOT CONFIGURED",
        PreparationError::UnsupportedProtocol(_) => "UNSUPPORTED PROTOCOL",
    };
    let message = error.to_string();
    HttpCompletion {
        diagnostic: "HTTP preparation failed",
        request_id,
        execution_id,
        response: status_response(status, &message),
        outcome: HttpOutcome::Failed(message),
        environment_update: None,
    }
}

fn changed_environment(
    original: Option<&Versioned<Environment>>,
    current: Option<&Versioned<Environment>>,
    original_entries: Option<&[crate::domain::catalog::EnvironmentEntry]>,
) -> Option<EnvironmentUpdate> {
    let (Some(original), Some(current), Some(original_entries)) =
        (original, current, original_entries)
    else {
        return None;
    };
    (current.value.entries != original_entries).then(|| EnvironmentUpdate {
        environment_id: original.value.id,
        expected_revision: original.revision,
        entries: current.value.entries.clone(),
    })
}

fn is_timeout_error(message: &str) -> bool {
    // The HTTP adapter normalizes reqwest timeouts; URLs in other errors are not classifiers.
    message == "HTTP request timed out"
}
