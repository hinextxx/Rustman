//! Headless scenario presentation uses the same application capture and reports.
use super::*;
use rustman_application::runner::{
    inputs::RuntimeInputs,
    scenario::{portable, CapturedScenario},
};

pub(super) async fn saved(
    args: &Args,
    ws: &DesktopWorkspace,
    cancel: CancellationToken,
) -> Result<u8, Failure> {
    let grpc = rustman_runner_host::grpc_service();
    match &args.command {
        Command::Scenarios => {
            let set = ws
                .scenario_repository()
                .list()
                .await
                .map_err(|_| Failure::input("Could not read scenarios"))?;
            let rows: Vec<_> = set
                .profiles
                .iter()
                .map(|p| serde_json::json!({"id":p.id,"name":p.name,"steps":p.steps.len()}))
                .collect();
            print_json(
                &serde_json::to_string_pretty(&rows)
                    .map_err(|_| Failure::input("Could not encode scenarios"))?,
            )?;
            Ok(0)
        }
        Command::ExportScenario { profile } => {
            let text = ws
                .export_scenario_bundle(*profile, Some(&grpc))
                .await
                .map_err(|_| Failure::input("Could not export scenario inputs"))?;
            print_json(&text)?;
            Ok(0)
        }
        Command::RunScenario {
            profile,
            inputs_stdin,
            approve_writes,
            report,
            junit,
        } => {
            let profile = ws
                .scenario_repository()
                .list()
                .await
                .map_err(|_| Failure::input("Could not read scenarios"))?
                .profiles
                .into_iter()
                .find(|p| p.id == *profile)
                .ok_or_else(|| Failure::input("Scenario does not exist"))?;
            let captured = ws
                .capture_scenario(profile, Some(&grpc))
                .await
                .map_err(|_| Failure::input("Scenario capture failed; nothing was sent"))?;
            let projection = ws
                .projection()
                .await
                .map_err(|_| Failure::input("Workspace settings unavailable"))?;
            let prep = rustman_application::tls::preparation_options(
                &projection.workspace.workspace.value,
                &rustman_infrastructure::network::preparation_options_from_environment(),
            );
            run(
                captured,
                Some(ws),
                prep,
                RunInputs {
                    stdin: *inputs_stdin,
                    writes: *approve_writes,
                    report: report.as_deref(),
                    junit: junit.as_deref(),
                },
                cancel,
            )
            .await
        }
        _ => Err(Failure::input("Invalid saved scenario command")),
    }
}

pub(super) async fn file(args: &Args, cancel: CancellationToken) -> Result<u8, Failure> {
    if args.database.is_some() || args.workspace.is_some() || args.storage_worker.is_some() {
        return Err(Failure::input(
            "Portable scenarios do not open workspace storage",
        ));
    }
    let (input, run_inputs) = match &args.command {
        Command::InspectScenario { input } => (input, None),
        Command::RunScenarioFile {
            input,
            inputs_stdin,
            approve_writes,
            report,
            junit,
        } => (
            input,
            Some(RunInputs {
                stdin: *inputs_stdin,
                writes: *approve_writes,
                report: report.as_deref(),
                junit: junit.as_deref(),
            }),
        ),
        _ => return Err(Failure::input("Invalid portable scenario command")),
    };
    let text = bundle::read(input).await?;
    let grpc = rustman_runner_host::grpc_service();
    let inspection = portable::inspect(&text, Some(&grpc))
        .map_err(|_| Failure::input("Invalid portable scenario"))?;
    let Some(inputs) = run_inputs else {
        print_json(
            &serde_json::to_string_pretty(&inspection)
                .map_err(|_| Failure::input("Could not encode inspection"))?,
        )?;
        return Ok(0);
    };
    outputs::validate_distinct(inputs.report, inputs.junit)?;
    for path in inputs.report.into_iter().chain(inputs.junit) {
        if let Ok(existing) = path.canonicalize() {
            if input.canonicalize().ok().as_ref() == Some(&existing)
                || std::env::current_exe().ok().as_ref() == Some(&existing)
                || existing.is_dir()
            {
                return Err(Failure::input(
                    "Report cannot overwrite scenario inputs, executable or directory",
                ));
            }
        }
    }
    use rustman_application::runner::preflight::RequirementKind;
    if inspection.excluded_authentication
        || inspection
            .requirements
            .iter()
            .any(|r| !matches!(r.kind, RequirementKind::Variable | RequirementKind::ApiKey))
    {
        return Err(Failure::input(
            "Portable scenario requires external configuration; inspect-scenario lists it",
        ));
    }
    let captured = portable::capture(&text, Some(&grpc))
        .map_err(|_| Failure::input("Scenario capture failed"))?;
    run(captured, None, Default::default(), inputs, cancel).await
}

struct RunInputs<'a> {
    stdin: bool,
    writes: bool,
    report: Option<&'a Path>,
    junit: Option<&'a Path>,
}
async fn run(
    mut captured: CapturedScenario,
    ws: Option<&DesktopWorkspace>,
    mut preparation: rustman_application::preparation::PreparationOptions,
    inputs: RunInputs<'_>,
    cancel: CancellationToken,
) -> Result<u8, Failure> {
    captured.review(&preparation).map_err(|_| Failure::input("Scenario static preflight failed; nothing was sent"))?;
    let writes = captured.profile().steps.iter().any(|s| {
        matches!(
            s.action,
            rustman_application::domain::scenario::StepAction::ModbusWriteReadback { .. }
        )
    });
    if writes && !inputs.writes {
        return Err(Failure::input("Review exact targets and values, then explicitly pass --approve-writes for this invocation; no traffic was sent"));
    }
    let values = if inputs.stdin {
        RuntimeInputs::parse(&secrets::read_bounded(&cancel).await?)
            .map_err(|_| Failure::input("Invalid bounded runtime inputs"))?
    } else {
        Default::default()
    };
    preparation.authentication = captured
        .bind_inputs(values, &preparation.authentication, ws.is_none())
        .map_err(|_| {
            Failure::input("Scenario runtime inputs are missing or invalid; nothing was sent")
        })?;
    if writes {
        let reviewed = captured.profile().clone();
        captured
            .authorize_industrial_writes(&reviewed)
            .map_err(|_| Failure::input("Write review rejected"))?;
    }
    if !captured.review(&preparation).map_err(|_| Failure::input("Scenario security preflight failed"))?.unavailable_credentials.is_empty() {
        return Err(Failure::input("A scenario session credential is unavailable; nothing was sent"));
    }
    if cancel.is_cancelled() {
        return Err(Failure::canceled());
    }
    let mut executor = rustman_runner_host::executor(
        rustman_runner_host::grpc_service(),
        Arc::new(rustman_infrastructure::script::ScriptWorkerClient::installed()),
        preparation.clone(),
    );
    if ws.is_none() {
        executor.http.artifacts = Arc::new(bundle::DenyArtifacts);
    }
    let id = ExecutionId::new();
    let (progress, _) = tokio::sync::watch::channel(RunProgress {
        id,
        total: captured.total(),
        completed: 0,
        active: None,
    });
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(u128::from(u64::MAX)) as u64;
    let result = captured.run(id, now, &executor, cancel, progress).await;
    preparation.authentication.clear_all();
    let json = result.export().map_err(|_| Failure {
        code: 4,
        message: "Scenario finished but report validation failed",
    })?;
    let output = print_json(&json);
    let save = if let Some(ws) = ws {
        ws.scenario_reports().save(&result).await.map(|_| ())
    } else {
        Ok(())
    };
    // Preserve authored identity when repeated steps reference the same saved request.
    let mut junit_report = result.report.clone();
    for (index, row) in junit_report.results.iter_mut().enumerate() {
        let step = result.steps[index % result.steps.len()].step_id;
        row.request_id = step.to_string().parse().expect("UUID step ID");
        row.name = format!(
            "{} [{}]",
            row.name.chars().take(100).collect::<String>(),
            step
        );
    }
    let export = outputs::export_files(&junit_report, json, inputs.report, inputs.junit).await;
    if output.is_err() || save.is_err() || export.is_err() {
        return Err(Failure {
            code: 4,
            message: "Scenario finished; one or more report outputs failed",
        });
    }
    Ok(match result.report.status {
        RunStatus::Completed => 0,
        RunStatus::Failed => 1,
        RunStatus::Canceled => 3,
    })
}
