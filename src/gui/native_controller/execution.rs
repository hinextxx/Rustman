use crate::gui::snapshot::{ResponseImageSnapshot, ResponseSnapshot};
pub(super) use rustman_application::http_execution::{EnvironmentUpdate, HttpOutcome};
use rustman_application::{
    catalog::Versioned,
    domain::{catalog::Environment, ExecutionId, RequestId},
    environment::DynamicValues,
    http_execution::{self},
    preparation::PreparationOptions,
    script::{ScriptExecutor, ScriptKeyValue, ScriptResponse},
};
use rustman_infrastructure::artifact::TokioArtifactReader;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

pub(super) struct HttpExecutionRequest {
    pub(super) request_id: RequestId,
    pub(super) execution_id: ExecutionId,
    pub(super) definition: rustman_application::domain::request::RequestDefinition,
    pub(super) environment: Option<Versioned<Environment>>,
    pub(super) dynamic: DynamicValues,
    pub(super) script_executor: Arc<dyn ScriptExecutor>,
    pub(super) cookie_store: rustman_network::HttpCookieStore,
    pub(super) preparation_options: PreparationOptions,
    pub(super) cancellation: CancellationToken,
}

pub(super) struct HttpCompletion {
    pub(super) request_id: RequestId,
    pub(super) execution_id: ExecutionId,
    pub(super) response: ResponseSnapshot,
    pub(super) outcome: HttpOutcome,
    pub(super) environment_update: Option<EnvironmentUpdate>,
}

pub(super) async fn execute_http_request_with_defaults(request: HttpExecutionRequest, defaults: Option<rustman_application::http_defaults::HttpDefaultsPlan>) -> HttpCompletion {
    let request_id = request.request_id;
    let execution_id = request.execution_id;
    // Report task failure through the same terminal path so the GUI cannot stay pending.
    tokio::spawn(async move { execute_http_request_inner_with_defaults(request, &TokioArtifactReader, defaults.as_ref()).await })
        .await
        .unwrap_or_else(|error| {
            failed(
                request_id,
                execution_id,
                format!("HTTP execution task failed: {error}"),
            )
        })
}

pub(super) use rustman_runner_host::CookieHttpTransport;

async fn execute_http_request_inner_with_defaults(
    request: HttpExecutionRequest,
    artifact_reader: &dyn rustman_application::preparation::ArtifactReader,
    defaults: Option<&rustman_application::http_defaults::HttpDefaultsPlan>,
) -> HttpCompletion {
    let transport = CookieHttpTransport(request.cookie_store);
    let request = http_execution::HttpExecutionRequest {
        request_id: request.request_id,
        execution_id: request.execution_id,
        definition: request.definition,
        environment: request.environment,
        dynamic: request.dynamic,
        script_executor: request.script_executor,
        preparation_options: request.preparation_options,
        cancellation: request.cancellation,
    };
    let result = http_execution::execute_http_request_with_defaults(request, artifact_reader, &transport, defaults).await;
    HttpCompletion {
        request_id: result.request_id,
        execution_id: result.execution_id,
        response: result.response.into(),
        outcome: result.outcome,
        environment_update: result.environment_update,
    }
}

impl From<http_execution::HttpResponse> for ResponseSnapshot {
    fn from(response: http_execution::HttpResponse) -> Self {
        Self {
            binary: response.binary,
            http_attempt: response.attempt.map(Arc::new),
            raw_body: response.raw_body,
            status_code: response.status_code,
            retention_notice: None,
            duration: response.duration,
            body: response.body,
            headers: response.headers,
            cookies: response.cookies,
            pre_request_console: response.pre_request_console,
            post_request_console: response.post_request_console,
            test_results: response.test_results.into_iter().map(Into::into).collect(),
            image: response.image.map(|image| ResponseImageSnapshot {
                bytes: image.bytes,
                mime_type: image.mime_type,
            }),
        }
    }
}

fn failed(request_id: RequestId, execution_id: ExecutionId, message: String) -> HttpCompletion {
    HttpCompletion {
        request_id,
        execution_id,
        response: status_response("REQUEST FAILED", &message),
        outcome: HttpOutcome::Failed(message),
        environment_update: None,
    }
}

pub(super) fn response_to_script(response: &ResponseSnapshot) -> ScriptResponse {
    ScriptResponse {
        status_code: response.status_code.clone(),
        duration: response.duration.clone(),
        body: response.body.clone(),
        headers: response
            .headers
            .iter()
            .map(|(key, value)| ScriptKeyValue {
                enabled: true,
                key: key.clone(),
                value: value.clone(),
            })
            .collect(),
        cookies: response.cookies.clone(),
    }
}

pub(super) fn apply_script_response(response: &mut ResponseSnapshot, script: ScriptResponse) {
    if script.body != response.body {
        response.binary = None;
        response.image = None;
        response.raw_body = None;
    }
    response.status_code = script.status_code;
    response.duration = script.duration;
    response.body = script.body;
    response.headers = script
        .headers
        .into_iter()
        .filter(|header| header.enabled)
        .map(|header| (header.key, header.value))
        .collect();
    response.cookies = script.cookies;
}

fn status_response(status: &str, message: &str) -> ResponseSnapshot {
    ResponseSnapshot {
        status_code: Some(status.into()),
        body: message.into(),
        ..Default::default()
    }
}
