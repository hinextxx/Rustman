//! Headless presentation/composition only. The application owns workflow semantics.
mod bundle;
mod outputs;
mod secrets;
mod scenarios;
use clap::{Parser, Subcommand};
use rustman_application::{
    desktop_workspace::DesktopWorkspace,
    domain::{ExecutionId, RunProfileId, WorkspaceId},
    runner::{RunProgress, RunStatus},
};
use rustman_infrastructure::storage::{StorageLimits, TursoStorageClient};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio_util::sync::CancellationToken;

#[derive(Parser)]
#[command(
    version,
    about = "Run saved Rustman profiles without a GUI",
    disable_help_subcommand = true
)]
struct Args {
    #[arg(long)]
    database: Option<PathBuf>,
    #[arg(long)]
    workspace: Option<WorkspaceId>,
    #[arg(long)]
    storage_worker: Option<PathBuf>,
    #[arg(skip)]
    isolated: bool,
    #[arg(skip)]
    runtime_inputs: Option<rustman_application::runner::inputs::RuntimeInputs>,
    #[command(subcommand)]
    command: Command,
}
#[derive(Subcommand)]
enum Command {
    /// List authored finite scenarios without execution.
    Scenarios,
    /// Export saved scenario inputs with credentials excluded; review before sharing.
    ExportScenario { #[arg(long)] profile: RunProfileId },
    /// Execute one captured scenario. Write approval is never persisted.
    RunScenario {
        #[arg(long)] profile: RunProfileId,
        #[arg(long)] inputs_stdin: bool,
        #[arg(long)] approve_writes: bool,
        #[arg(long)] report: Option<PathBuf>,
        #[arg(long)] junit: Option<PathBuf>,
    },
    /// Inspect a portable scenario without storage or protocol traffic.
    InspectScenario { #[arg(long)] input: PathBuf },
    /// Run portable scenario inputs without opening any user workspace.
    RunScenarioFile {
        #[arg(long)] input: PathBuf,
        #[arg(long)] inputs_stdin: bool,
        #[arg(long)] approve_writes: bool,
        #[arg(long)] report: Option<PathBuf>,
        #[arg(long)] junit: Option<PathBuf>,
    },
    /// Inspect portable profiles and external requirements without storage or traffic.
    InspectBundle {
        #[arg(long)]
        input: PathBuf,
    },
    /// Run a portable workflow in a disposable isolated workspace.
    RunBundle {
        #[arg(long)]
        input: PathBuf,
        /// One-based profile number from inspect-bundle.
        #[arg(long, default_value_t = 1)]
        profile: usize,
        #[arg(long)]
        report: Option<PathBuf>,
        /// Write an additional JUnit XML report to this explicit destination.
        #[arg(long)]
        junit: Option<PathBuf>,
        #[arg(long)]
        inputs_stdin: bool,
    },
    /// List profile identities and names; never executes traffic.
    Profiles,
    /// Capture and execute the current saved profile once, without retries.
    Run {
        #[arg(long)]
        profile: RunProfileId,
        /// Write an owner-only JSON report outside the database directory.
        #[arg(long)]
        report: Option<PathBuf>,
        /// Write an additional JUnit XML report to this explicit destination.
        #[arg(long)]
        junit: Option<PathBuf>,
        /// Read bounded session API keys from stdin, not arguments or saved settings.
        #[arg(long)]
        secrets_stdin: bool,
        /// Read named run-local variables and API keys from bounded JSON stdin.
        #[arg(long, conflicts_with = "secrets_stdin")]
        inputs_stdin: bool,
    },
}
struct Failure {
    code: u8,
    message: &'static str,
}
impl Failure {
    fn input(message: &'static str) -> Self {
        Self { code: 2, message }
    }
    fn canceled() -> Self {
        Self {
            code: 3,
            message: "Canceled before execution",
        }
    }
}
fn main() -> std::process::ExitCode {
    let args = Args::parse();
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(r) => r,
        Err(_) => {
            eprintln!("Could not start runtime");
            return 2.into();
        }
    };
    let result = runtime.block_on(async move {
        let cancellation = CancellationToken::new();
        let stop = cancellation.clone();
        let signal = tokio::spawn(async move {
            if tokio::signal::ctrl_c().await.is_ok() {
                stop.cancel();
            }
        });
        let result = execute(args, cancellation).await;
        signal.abort();
        result
    });
    match result {
        Ok(code) => code.into(),
        Err(error) => {
            eprintln!("{}", error.message);
            error.code.into()
        }
    }
}
fn validate_paths(args: &Args) -> Result<(), Failure> {
    let (Some(database), Some(worker)) = (&args.database, &args.storage_worker) else {
        return Err(Failure::input(
            "Specify a database, workspace and trusted storage-worker executable",
        ));
    };
    if args.workspace.is_none() || !database.is_file() || !worker.is_file() {
        return Err(Failure::input(
            "Specify an existing native database and trusted storage-worker executable",
        ));
    }
    if let Command::Run { report, junit, .. } | Command::RunScenario { report, junit, .. } = &args.command {
        outputs::validate_distinct(report.as_deref(), junit.as_deref())?;
        for path in report.iter().chain(junit.iter()) {
            let parent = path
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new("."));
            let parent = parent
                .canonicalize()
                .map_err(|_| Failure::input("Report directory is unavailable"))?;
            let db = database
                .canonicalize()
                .map_err(|_| Failure::input("Database is unavailable"))?;
            if db.parent().is_some_and(|p| parent.starts_with(p)) || path.file_name().is_none() {
                return Err(Failure::input(
                    "Report destination must be outside the database directory",
                ));
            }
            if let Ok(existing) = path.canonicalize() {
                if worker.canonicalize().ok().as_ref() == Some(&existing)
                    || std::env::current_exe().ok().as_ref() == Some(&existing)
                    || existing.is_dir()
                {
                    return Err(Failure::input(
                        "Report destination cannot replace an executable or directory",
                    ));
                }
            }
        }
    }
    Ok(())
}
async fn execute(args: Args, cancellation: CancellationToken) -> Result<u8, Failure> {
    if matches!(
        args.command,
        Command::InspectBundle { .. } | Command::RunBundle { .. }
    ) {
        return bundle::execute(args, cancellation).await;
    }
    if matches!(args.command, Command::InspectScenario {..} | Command::RunScenarioFile {..}) {
        return scenarios::file(&args, cancellation).await;
    }
    validate_paths(&args)?;
    let owner = TursoStorageClient::connect(
        args.storage_worker.as_ref().expect("validated worker"),
        args.database.as_ref().expect("validated database"),
        StorageLimits::default(),
    )
    .await
    .map_err(|_| Failure::input("Could not open native storage; check the worker and database"))?;
    let result = execute_open(&args, &owner, cancellation).await;
    owner.close().await;
    result
}
async fn execute_open(
    args: &Args,
    owner: &TursoStorageClient,
    cancellation: CancellationToken,
) -> Result<u8, Failure> {
    let ws = DesktopWorkspace::load(
        args.workspace
            .ok_or_else(|| Failure::input("Specify a workspace identity"))?,
        Arc::new(owner.clone()),
    )
    .await
    .map_err(|_| Failure::input("Workspace is unavailable in the specified database"))?;
    if matches!(args.command, Command::Scenarios | Command::ExportScenario {..} | Command::RunScenario {..}) {
        return scenarios::saved(args, &ws, cancellation).await;
    }
    match &args.command {
        Command::Scenarios | Command::ExportScenario {..} | Command::RunScenario {..}
        | Command::InspectScenario {..} | Command::RunScenarioFile {..} => Err(Failure::input("Invalid scenario dispatch")),
        Command::InspectBundle { .. } | Command::RunBundle { .. } => {
            Err(Failure::input("Invalid command dispatch"))
        }
        Command::Profiles => {
            let profiles = ws
                .run_profiles()
                .await
                .map_err(|_| Failure::input("Could not read run profiles"))?;
            let rows = profiles
                .profiles
                .iter()
                .map(|profile| {
                    serde_json::json!({
                        "id": profile.id,
                        "name": profile.name,
                        "collection": profile.collection,
                        "steps": profile.request_ids.len(),
                        "environment": profile.environment,
                    })
                })
                .collect::<Vec<_>>();
            print_json(
                &serde_json::to_string_pretty(&rows)
                    .map_err(|_| Failure::input("Could not encode profile list"))?,
            )?;
            Ok(0)
        }
        Command::Run {
            profile,
            report,
            junit,
            secrets_stdin,
            inputs_stdin,
        } => {
            let grpc = rustman_runner_host::grpc_service();
            let mut plan = ws.capture_profile(*profile, Some(&grpc)).await.map_err(|_| {
                Failure::input(
                    "Profile is invalid or references missing/unsupported requests or environments; reload and validate it in Rustman",
                )
            })?;
            let projection = ws
                .projection()
                .await
                .map_err(|_| Failure::input("Workspace settings are unavailable"))?;
            let mut preparation = rustman_application::tls::preparation_options(
                &projection.workspace.workspace.value,
                &if args.isolated {
                    Default::default()
                } else {
                    rustman_infrastructure::network::preparation_options_from_environment()
                },
            );
            if *secrets_stdin {
                secrets::read_and_apply(&plan, &preparation.authentication, &cancellation).await?;
            }
            let inputs = if *inputs_stdin {
                rustman_application::runner::inputs::RuntimeInputs::parse(
                    &secrets::read_bounded(&cancellation).await?,
                )
                .map_err(|_| Failure::input("Invalid runtime input JSON or bounds"))?
            } else {
                args.runtime_inputs.clone().unwrap_or_default()
            };
            preparation.authentication = plan
                .bind_inputs(inputs, &preparation.authentication, args.isolated)
                .map_err(|error| {
                    eprintln!("{error}");
                    Failure::input("Workflow preflight failed; no requests were sent")
                })?;
            if cancellation.is_cancelled() {
                return Err(Failure::canceled());
            }
            let mut executor = rustman_runner_host::executor(
                grpc,
                Arc::new(rustman_infrastructure::script::ScriptWorkerClient::installed()),
                preparation.clone(),
            );
            if args.isolated {
                executor.http.artifacts = Arc::new(bundle::DenyArtifacts);
            }
            let id = ExecutionId::new();
            let (progress, _) = tokio::sync::watch::channel(RunProgress {
                id,
                completed: 0,
                total: plan.total(),
                active: None,
            });
            let started = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis()
                .min(u128::from(u64::MAX)) as u64;
            let result = rustman_application::runner::fixtures::run_with_fixtures(
                plan,
                id,
                started,
                &executor,
                &preparation.authentication,
                cancellation,
                progress,
                rustman_runner_host::local_fixtures(),
            )
            .await
            .map_err(|_| Failure::input("Workflow fixture startup or cleanup failed"))?;
            preparation.authentication.clear_all();
            let json =
                rustman_application::runner::reports::export_report(&result).map_err(|_| {
                    Failure {
                        code: 4,
                        message: "Run finished, but the summary exceeds the export limit",
                    }
                })?;
            let output = print_json(&json);
            let save = ws.save_run_report(&result).await;
            let export =
                outputs::export_files(&result, json, report.as_deref(), junit.as_deref()).await;
            if output.is_err() || save.is_err() || export.is_err() {
                return Err(Failure {
                    code: 4,
                    message: "Run finished; one or more report outputs failed. Check stdout, saved summaries and the export destination",
                });
            }
            Ok(match result.status {
                RunStatus::Completed => 0,
                RunStatus::Failed => 1,
                RunStatus::Canceled => 3,
            })
        }
    }
}
fn print_json(value: &str) -> Result<(), Failure> {
    use std::io::Write;
    let mut out = std::io::stdout().lock();
    writeln!(out, "{value}").map_err(|_| Failure {
        code: 4,
        message: "Could not write JSON output",
    })
}
