//! Real subprocess stalls through the HTTP use case, with independently observed traffic.
//! These fixtures qualify failure reporting and cleanup, not the historical startup cause.
use super::{definition, execute};
use anyhow::{Result, ensure};
use rustman_application::{domain::RequestId, http_execution::HttpOutcome};
use rustman_infrastructure::script::ScriptWorkerClient;
use rustman_network::test_support::{LocalHttpResponse, LocalHttpServer};
use std::{
    os::unix::fs::PermissionsExt,
    path::Path,
    process::{Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};
use tokio_util::sync::CancellationToken;

pub(super) async fn qualify(root: &Path) -> Result<()> {
    let mut receipts = Vec::new();
    for (name, body, expected) in [
        (
            "startup",
            "exec /bin/sleep 10",
            "Script worker startup timed out",
        ),
        (
            "input",
            "printf RMSW0003\nexec /bin/sleep 10",
            "Script worker input delivery timed out",
        ),
        (
            "execution",
            "printf RMSW0003\n/bin/cat >/dev/null\nexec /bin/sleep 10",
            "Script worker execution timed out",
        ),
    ] {
        let path = root.join(format!("stall-{name}"));
        std::fs::write(
            &path,
            format!("#!/bin/sh\nprintf '%s' \"$$\" > \"$0.pid\"\n{body}\n"),
        )?;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700))?;
        // The production deadline is retained; only the peer process is replaced.
        let worker = Arc::new(ScriptWorkerClient::new(&path));
        let source = "// bounded input-delivery pressure\n".repeat(6000);
        for post in [false, true] {
            let hits = Arc::new(AtomicUsize::new(0));
            let observed = hits.clone();
            let server = LocalHttpServer::spawn(2, move |_, _| {
                observed.fetch_add(1, Ordering::SeqCst);
                LocalHttpResponse::json("{\"retained\":true}")
            })
            .await;
            let request = definition(
                server.url("/script-timeout"),
                (!post).then_some(source.as_str()),
                post.then_some(source.as_str()),
                3000,
            );
            let result = execute(
                RequestId::new(),
                request,
                worker.clone(),
                CancellationToken::new(),
            )
            .await;
            server.abort();
            ensure_reaped(&path)?;
            ensure!(matches!(result.outcome, HttpOutcome::TimedOut));
            ensure!(result.diagnostic == expected);
            ensure!(result.environment_update.is_none());
            ensure!(
                hits.load(Ordering::SeqCst) == usize::from(post),
                "unexpected HTTP admission or replay"
            );
            if post {
                ensure!(
                    result
                        .response
                        .status_code
                        .as_deref()
                        .is_some_and(|s| s.starts_with("200"))
                );
                ensure!(
                    result.response.body.contains("\"retained\": true")
                        || result.response.body == "{\"retained\":true}"
                );
                ensure!(result.response.post_request_console.as_deref() == Some(expected));
            } else {
                ensure!(result.response.status_code.as_deref() == Some("SCRIPT TIMEOUT"));
                ensure!(result.response.body == expected);
                ensure!(result.response.attempt.is_none());
            }
            receipts.push(serde_json::json!({
                "stage": name, "phase": if post { "post" } else { "pre" },
                "message": expected, "http_requests": hits.load(Ordering::SeqCst),
                "worker_reaped": true,
            }));
        }
    }
    std::fs::write(
        root.join("script-stages.json"),
        serde_json::to_vec_pretty(&receipts)?,
    )?;
    Ok(())
}

fn ensure_reaped(worker: &Path) -> Result<()> {
    let pid = std::fs::read_to_string(worker.with_extension("pid"))?;
    ensure!(
        !Command::new("/bin/kill")
            .args(["-0", pid.trim()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()?
            .success(),
        "script fixture still exists after terminal completion"
    );
    Ok(())
}
