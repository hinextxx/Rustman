//! Real HTTP client/service acceptance of frozen preparation metadata, without a test harness.
use rustman_application::{
    domain::{ExecutionId, RequestId, request::*},
    environment::DynamicValues,
    http_execution::{
        HttpExecutionRequest, HttpOutcome, HttpTransport, HttpTransportSession,
        execute_http_request,
    },
    preparation::{Artifact, ArtifactError, ArtifactReader, PreparationOptions},
    script::{ScriptExecutionError, ScriptExecutor, ScriptInput, ScriptOutput},
};
use rustman_protocol_runtime::{AdapterRegistration, spawn_protocol_runtime};
use rustman_simulator::SimulatorManager;
use rustman_simulator_api::*;
use std::{sync::Arc, time::Duration};
use tokio_util::sync::CancellationToken;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
struct Transport;
impl HttpTransport for Transport {
    fn open(&self) -> HttpTransportSession {
        let (commands, events) = spawn_protocol_runtime(vec![AdapterRegistration::of::<
            rustman_network::HttpAdapter,
        >()]);
        HttpTransportSession {
            commands: Box::new(commands),
            events: Box::new(events),
        }
    }
}
struct NoArtifacts;
#[async_trait::async_trait]
impl ArtifactReader for NoArtifacts {
    async fn read(&self, _: &str, _: u64) -> std::result::Result<Artifact, ArtifactError> {
        Err(ArtifactError::Unavailable)
    }
}
struct NoScripts;
#[async_trait::async_trait]
impl ScriptExecutor for NoScripts {
    async fn execute(
        &self,
        _: ScriptInput,
        _: CancellationToken,
    ) -> std::result::Result<ScriptOutput, ScriptExecutionError> {
        Err(ScriptExecutionError::Unavailable)
    }
}
fn request(definition: RequestDefinition) -> HttpExecutionRequest {
    HttpExecutionRequest {
        request_id: RequestId::new(),
        execution_id: ExecutionId::new(),
        definition,
        environment: None,
        dynamic: DynamicValues {
            now: String::new(),
            timestamp: "123".into(),
            uuid_v4: String::new(),
            uuid_v7: String::new(),
        },
        script_executor: Arc::new(NoScripts),
        preparation_options: PreparationOptions::default(),
        cancellation: CancellationToken::new(),
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    tokio::time::timeout(Duration::from_secs(30), qualify()).await?
}

async fn qualify() -> Result<()> {
    let root = std::path::PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?)
        .join(format!("http-attempt-{}", std::process::id()));
    std::fs::create_dir(&root)?;
    let manager = SimulatorManager::default();
    let exact_json = r#"{"huge":900719925474099312345678901234567890,"fraction":0.12345678901234567890123456789,"timestamp":"before","a/b":{"~key":[1,2]}}"#;
    let mut profile = SimulatorProfile::loopback(SimulatorKind::Http);
    profile.config = SimulatorConfig::Http(HttpServerConfig {
        tls: None,
        routes: vec![
            HttpRouteConfig {
                enabled: true,
                name: "Precision".into(),
                method: HttpRouteMethod::Get,
                path: "/precision".into(),
                response: HttpResponseConfig {
                    body: exact_json.into(),
                    ..Default::default()
                },
            },
            HttpRouteConfig {
                enabled: true,
                name: "Private path".into(),
                method: HttpRouteMethod::Post,
                path: "/PRIVATE-MARKER".into(),
                response: HttpResponseConfig {
                    body: "accepted".into(),
                    ..Default::default()
                },
            },
        ],
    });
    let SimulatorResult::Started(instance) =
        manager.execute(SimulatorCommand::Start { profile }).await?
    else {
        return Err("Missing service".into());
    };
    let definition = RequestDefinition {
        name: "Attempt fixture".into(),
        variables: vec![InputRow {
            enabled: true,
            key: "secret".into(),
            value: "PRIVATE-MARKER".into(),
        }],
        protocol: ProtocolDefinition::Http(HttpDefinition {
            method: HttpMethod::Post,
            url: format!(
                "http://{}/{{{{secret}}}}?token={{{{secret}}}}",
                instance.bound_address
            ),
            headers: vec![InputRow {
                enabled: true,
                key: "x-private-key".into(),
                value: "PRIVATE-MARKER".into(),
            }],
            auth: Authorization::Bearer {
                token: "{{secret}}".into(),
            },
            body: HttpBody::Text {
                content: "{{secret}}".into(),
                media_type: Some("text/plain".into()),
            },
            ..Default::default()
        }),
    };
    let first = request(definition.clone());
    let first_id = first.execution_id;
    let request_id = first.request_id;
    let complete = execute_http_request(first, &NoArtifacts, &Transport).await;
    assert!(matches!(complete.outcome, HttpOutcome::Completed));
    assert_eq!(complete.response.body, "accepted");
    let inspection = complete.response.attempt.ok_or("Missing attempt")?;
    assert_eq!(inspection.execution_id, first_id);
    assert_eq!(inspection.request_id, request_id);
    assert!(inspection.transport_admitted);
    let frozen = inspection.text();
    assert!(frozen.contains("Method: POST") && frozen.contains("Payload bytes: 14"));
    assert!(!frozen.contains("PRIVATE-MARKER") && !frozen.contains("x-private-key"));
    assert!(inspection.retained_bytes() < 4096);
    let mut changed = definition.clone();
    if let ProtocolDefinition::Http(http) = &mut changed.protocol {
        http.url = "http://{{missing}}/".into();
    }
    let rejected = execute_http_request(request(changed), &NoArtifacts, &Transport).await;
    assert!(matches!(rejected.outcome, HttpOutcome::Failed(_)));
    assert!(rejected.response.attempt.is_none());
    assert_eq!(inspection.text(), frozen);
    let complete = execute_http_request(
        request(RequestDefinition::new(
            "Precision",
            ProtocolDefinition::Http(HttpDefinition {
                url: format!("http://{}/precision", instance.bound_address),
                policy: RequestPolicy {
                    pretty_print_response: true,
                    ..Default::default()
                },
                ..Default::default()
            }),
        )),
        &NoArtifacts,
        &Transport,
    )
    .await;
    assert!(matches!(complete.outcome, HttpOutcome::Completed));
    let retained = complete
        .response
        .raw_body
        .as_ref()
        .unwrap_or(&complete.response.body);
    assert_eq!(retained, exact_json);
    assert!(
        complete
            .response
            .body
            .contains("900719925474099312345678901234567890")
    );
    use rustman_application::json_inspection::JsonDocument;
    let before = JsonDocument::parse(retained)?;
    assert_eq!(before.inspect("/a~1b/~0key/0")?, "1");
    assert!(before.inspect("/a~1b/~0key/01").is_err());
    let changed = JsonDocument::parse(&retained.replace("before", "after"))?;
    assert!(
        before
            .compare(&changed, &["/timestamp".into()])?
            .contains("Unchanged structure")
    );
    assert!(
        !before
            .compare(&changed, &[])?
            .contains("Unchanged structure")
    );
    let precision = JsonDocument::parse(&retained.replace("567890", "567891"))?;
    assert!(
        !before
            .compare(&precision, &[])?
            .contains("Unchanged structure")
    );
    let reordered = JsonDocument::parse(&retained.replace("[1,2]", "[2,1]"))?;
    assert!(
        !before
            .compare(&reordered, &[])?
            .contains("Unchanged structure")
    );
    assert!(before.compare(&changed, &["/missing".into()]).is_err());
    assert!(before.compare(&changed, &[String::new()]).is_err());
    assert!(
        before
            .compare(&changed, &["/a~1b".into(), "/a~1b/~0key".into()])
            .is_err()
    );
    assert!(JsonDocument::parse(r#"{"a":1,"\u0061":2}"#).is_err());
    assert!(JsonDocument::parse(&format!("[{}]", "0,".repeat(5000) + "0")).is_err());
    assert!(JsonDocument::parse(&format!("\"{}\"", "x".repeat(65536))).is_err());
    assert_eq!(before.inspect("/timestamp")?, "\"before\"");
    assert!(
        before
            .locations()
            .entries
            .iter()
            .any(|entry| entry.pointer == "/a~1b/~0key/0")
    );
    manager
        .execute(SimulatorCommand::Stop {
            simulator_id: instance.id,
        })
        .await?;
    let failed = execute_http_request(request(definition), &NoArtifacts, &Transport).await;
    assert!(matches!(failed.outcome, HttpOutcome::Failed(_)));
    let failed = failed
        .response
        .attempt
        .ok_or("Transport failure must retain prepared metadata")?;
    assert_ne!(failed.execution_id, first_id);
    assert!(failed.transport_admitted);
    std::fs::write(
        root.join("result.txt"),
        "PASS: real HTTP success, template/auth redaction, bounded frozen identity, preparation failure and refused transport admission distinction. Exact JSON numeric tokens, duplicate rejection, explicit exclusions and array order also verified. Internal loopback only.\n",
    )?;
    println!("PASS: {}", root.display());
    Ok(())
}
