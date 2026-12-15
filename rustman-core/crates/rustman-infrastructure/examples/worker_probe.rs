//! Finite startup measurements through the production client, without payload logging.
use rustman_infrastructure::script::ScriptWorkerClient;
use rustman_script_api::{
    ScriptAuthorization, ScriptBody, ScriptExecutionError, ScriptInput, ScriptPhase, ScriptRequest,
    ScriptRequestSettings, ScriptResponse,
};
use std::{path::PathBuf, process::ExitCode, time::Duration};
use tokio_util::sync::CancellationToken;

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    let args = std::env::args_os().skip(1).collect::<Vec<_>>();
    let count = args
        .get(1)
        .and_then(|s| s.to_str())
        .and_then(|s| s.parse::<usize>().ok());
    let Some(count) = count.filter(|n| (1..=1000).contains(n)) else {
        eprintln!("Usage: worker_probe WORKER_EXECUTABLE COUNT (1-1000) [post-noop|pre-comments]");
        return ExitCode::from(2);
    };
    let workload = match args.get(2) {
        None => "post-noop",
        Some(value) => match value.to_str() {
            Some(value) => value,
            None => return ExitCode::from(2),
        },
    };
    if !(2..=3).contains(&args.len()) || !matches!(workload, "post-noop" | "pre-comments") {
        return ExitCode::from(2);
    }
    let input = probe_input(workload);
    let client = ScriptWorkerClient::new(PathBuf::from(&args[0]));
    let millis = |time: Option<Duration>| time.map(|d| d.as_secs_f64() * 1000.);
    let mut failed = false;
    for sample in 0..count {
        let observation = client
            .execute_observed(input.clone(), CancellationToken::new())
            .await;
        let error = observation.result.as_ref().err().map(|e| e.safe_message());
        let (stage, fault) = match observation.result.as_ref().err() {
            Some(ScriptExecutionError::Lifecycle { stage, fault }) => {
                (Some(format!("{stage:?}")), Some(format!("{fault:?}")))
            }
            _ => (None, None),
        };
        failed |= error.is_some();
        let t = observation.timings;
        println!(
            "{}",
            serde_json::json!({
                "sample":sample, "first_in_probe":sample == 0, "workload":workload,
                "error":error, "stage":stage, "fault":fault,
                "spawned_ms":millis(t.spawned),
                "ready_ms":millis(t.ready), "input_sent_ms":millis(t.input_sent),
                "output_received_ms":millis(t.output_received),
                "completed_ms":t.completed.as_secs_f64()*1000.,
            })
        );
    }
    ExitCode::from(u8::from(failed))
}

fn probe_input(workload: &str) -> ScriptInput {
    if workload == "pre-comments" {
        ScriptInput {
            phase: ScriptPhase::PreRequest,
            source: "// Startup acceptance comment\n".repeat(80),
            request: Some(ScriptRequest {
                name: "Worker startup probe".into(),
                method: "GET".into(),
                url: "http://127.0.0.1/never-sent".into(),
                params: vec![],
                headers: vec![],
                body: ScriptBody::None,
                auth: ScriptAuthorization::None,
                variables: vec![],
                settings: ScriptRequestSettings {
                    use_workspace_proxy: false,
                    follow_redirects: false,
                    timeout_ms: 3000,
                    store_received_cookies: false,
                    pretty_print_response: false,
                    accept_invalid_certificates: false,
                    accept_invalid_hostnames: false,
                },
            }),
            response: None,
            environment: None,
        }
    } else {
        ScriptInput {
            phase: ScriptPhase::PostRequest,
            source: "// no-op".into(),
            request: None,
            response: Some(ScriptResponse {
                status_code: Some("200".into()),
                duration: None,
                body: String::new(),
                headers: vec![],
                cookies: None,
            }),
            environment: None,
        }
    }
}
