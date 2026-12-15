//! Bounded real HTTP binary-body acceptance; no unit cases or external endpoints.
use anyhow::{Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use rustman_application::{
    domain::{ExecutionId, RequestId, request::*},
    environment::DynamicValues,
    http_execution::{BinaryDecoding, HttpExecutionRequest, HttpOutcome, execute_http_request},
    preparation::PreparationOptions,
};
use rustman_infrastructure::{artifact::TokioArtifactReader, script::ScriptWorkerClient};
use rustman_network::test_support::{LocalHttpResponse, LocalHttpServer};
use rustman_runner_host::CookieHttpTransport;
use std::{path::PathBuf, sync::Arc, time::Duration};
use tokio_util::sync::CancellationToken;

#[tokio::main]
async fn main() -> Result<()> {
    tokio::time::timeout(Duration::from_secs(60), qualify()).await?
}
async fn qualify() -> Result<()> {
    let root = PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?)
        .join(format!("http-binary-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root)?;
    let bytes: Vec<u8> = (0..65536).map(|i| (i % 256) as u8).collect();
    let cases = vec![
        ("application/octet-stream", bytes.clone(), false),
        (
            "application/octet-stream",
            "é".repeat(4097).into_bytes(),
            false,
        ),
        ("text/plain", vec![0xff, 0, 0x0a], false),
        ("text/plain", b"text\r\n".to_vec(), false),
        ("application/octet-stream", b"12".to_vec(), true),
        (
            "application/octet-stream",
            vec![0xff; 16 * 1024 * 1024 + 1],
            false,
        ),
    ];
    let served = cases.clone();
    let server = LocalHttpServer::spawn(cases.len(), move |index, _| {
        LocalHttpResponse::new(
            "200 OK",
            &[("Content-Type", served[index].0)],
            &served[index].1,
        )
    })
    .await;
    let scripts = Arc::new(ScriptWorkerClient::new(
        PathBuf::from(std::env::var("CARGO_TARGET_DIR")?).join("debug/rustman-script-worker"),
    ));
    for (index, (kind, expected, post)) in cases.into_iter().enumerate() {
        let completion = execute_http_request(
            HttpExecutionRequest {
                request_id: RequestId::new(),
                execution_id: ExecutionId::new(),
                definition: RequestDefinition::new(
                    "Binary fixture",
                    ProtocolDefinition::Http(HttpDefinition {
                        url: server.url("/bytes"),
                        scripts: Scripts {
                            before: None,
                            after: post
                                .then(|| "throw new Error('must not execute on preview');".into()),
                        },
                        ..Default::default()
                    }),
                ),
                environment: None,
                dynamic: DynamicValues {
                    now: String::new(),
                    timestamp: String::new(),
                    uuid_v4: String::new(),
                    uuid_v7: String::new(),
                },
                script_executor: scripts.clone(),
                preparation_options: PreparationOptions::default(),
                cancellation: CancellationToken::new(),
            },
            &TokioArtifactReader,
            &CookieHttpTransport(Default::default()),
        )
        .await;
        if index == 5 {
            ensure!(
                matches!(completion.outcome, HttpOutcome::Failed(_)),
                "Oversized transport body must fail"
            );
            ensure!(
                completion.response.binary.is_none(),
                "No truncated successful capture"
            );
            continue;
        }
        if post {
            ensure!(matches!(completion.outcome, HttpOutcome::Failed(_)));
            ensure!(
                completion
                    .response
                    .post_request_console
                    .as_deref()
                    .unwrap()
                    .contains("not run")
            );
        } else {
            ensure!(
                matches!(completion.outcome, HttpOutcome::Completed),
                "{}",
                completion.outcome.message()
            );
        }
        if kind == "text/plain" && std::str::from_utf8(&expected).is_ok() {
            ensure!(completion.response.binary.is_none());
            ensure!(completion.response.body.as_bytes() == expected);
            continue;
        }
        let body = completion.response.binary.expect("Binary projection");
        ensure!(body.bytes().unwrap() == expected && body.received_bytes() == expected.len());
        let preview = body.preview(BinaryDecoding::Hex).unwrap();
        ensure!(preview.shown_bytes == expected.len().min(4096) && preview.text.len() <= 4096 * 3);
        ensure!(
            STANDARD.decode(body.preview(BinaryDecoding::Base64).unwrap().text)?
                == expected[..expected.len().min(4096)]
        );
        ensure!(
            body.preview(BinaryDecoding::Utf8).is_ok() == std::str::from_utf8(&expected).is_ok()
        );
        let output = root.join(format!("response-{index}.bin"));
        std::fs::write(&output, body.bytes().unwrap())?;
        ensure!(std::fs::read(output)? == expected);
    }
    println!(
        "PASS exact export, bounded hex/Base64/strict UTF-8, CRLF text, binary post-script guard, oversized transport rejection: {}",
        root.display()
    );
    Ok(())
}
