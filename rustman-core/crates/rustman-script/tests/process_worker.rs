use std::time::Duration;

use rustman_infrastructure::script::ScriptWorkerClient;
use rustman_script_api::{
    ScriptAuthorization, ScriptBody, ScriptExecutionError, ScriptExecutor, ScriptInput,
    ScriptPhase, ScriptRequest, ScriptRequestSettings,
};
use tokio_util::sync::CancellationToken;

fn input(source: &str) -> ScriptInput {
    ScriptInput {
        phase: ScriptPhase::PreRequest,
        source: source.into(),
        request: Some(ScriptRequest {
            name: "Example".into(),
            method: "GET".into(),
            url: "https://example.test".into(),
            params: Vec::new(),
            headers: Vec::new(),
            body: ScriptBody::None,
            auth: ScriptAuthorization::None,
            variables: Vec::new(),
            settings: ScriptRequestSettings {
                use_workspace_proxy: false,
                follow_redirects: true,
                timeout_ms: 30_000,
                store_received_cookies: true,
                pretty_print_response: true,
                accept_invalid_certificates: false,
                accept_invalid_hostnames: false,
            },
        }),
        response: None,
        environment: None,
    }
}

fn client() -> ScriptWorkerClient {
    ScriptWorkerClient::new(env!("CARGO_BIN_EXE_rustman-script-worker"))
}

#[tokio::test]
async fn process_worker_round_trips_without_host_capabilities() {
    let output = client()
        .execute(
            input(
                "request.url += '/worker'; console.log(typeof fetch, typeof process, typeof require);",
            ),
            CancellationToken::new(),
        )
        .await
        .unwrap();
    assert_eq!(output.request.unwrap().url, "https://example.test/worker");
    assert_eq!(
        output.console[0].message,
        "\"undefined\" \"undefined\" \"undefined\""
    );
}

#[tokio::test]
async fn process_worker_honors_timeout_and_pre_cancellation() {
    let timed_out = client()
        .with_timeout(Duration::from_millis(1))
        .execute(input("while (true) {}"), CancellationToken::new())
        .await
        .unwrap_err();
    assert!(timed_out.is_timeout(), "{timed_out:?}");

    let cancellation = CancellationToken::new();
    cancellation.cancel();
    let canceled = client()
        .execute(input("request.url += '/never';"), cancellation)
        .await
        .unwrap_err();
    assert_eq!(canceled, ScriptExecutionError::Canceled);
}

#[tokio::test]
async fn cold_and_warm_workers_keep_the_same_deadline_and_safe_results() {
    // Each call is a fresh process, including the first invocation after linking.
    for index in 0..8 {
        let started = std::time::Instant::now();
        let result = client()
            .execute(
                input("request.url += '/checked';"),
                CancellationToken::new(),
            )
            .await;
        eprintln!(
            "worker iteration {index}: {} ms",
            started.elapsed().as_millis()
        );
        assert!(
            result.is_ok(),
            "worker iteration {index}: {:?}",
            result.err()
        );
    }
}

#[tokio::test]
async fn worker_timings_observe_the_production_execution_path() {
    let observation = client()
        .execute_observed(input("// no-op"), CancellationToken::new())
        .await;
    assert!(observation.result.is_ok());
    let timings = observation.timings;
    assert!(timings.spawned.unwrap() <= timings.ready.unwrap());
    assert!(timings.ready.unwrap() <= timings.input_sent.unwrap());
    assert!(timings.input_sent.unwrap() <= timings.output_received.unwrap());
    assert!(timings.output_received.unwrap() <= timings.completed);
    let token = CancellationToken::new();
    token.cancel();
    let observation = client().execute_observed(input("// canceled"), token).await;
    assert_eq!(observation.result, Err(ScriptExecutionError::Canceled));
    assert!(observation.timings.spawned.is_none());
}
