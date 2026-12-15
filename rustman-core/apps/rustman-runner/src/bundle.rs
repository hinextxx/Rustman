//! Disposable composition reuses the normal runner and atomic exchange APIs.
use super::*;
use rustman_application::{
    exchange::{ConflictPolicy, MAX_EXCHANGE_BYTES},
    preparation::{Artifact, ArtifactError, ArtifactReader},
};
use tokio::io::AsyncReadExt;

pub(super) struct DenyArtifacts;
#[async_trait::async_trait]
impl ArtifactReader for DenyArtifacts {
    async fn read(&self, _: &str, _: u64) -> Result<Artifact, ArtifactError> {
        // This boundary also rejects file bodies introduced by pre-request scripts.
        Err(ArtifactError::Unavailable)
    }
}
pub(super) async fn read(path: &Path) -> Result<String, Failure> {
    if !tokio::fs::metadata(path).await.is_ok_and(|m| m.is_file()) {
        return Err(Failure::input("Bundle must be a regular file"));
    }
    let file = tokio::fs::File::open(path)
        .await
        .map_err(|_| Failure::input("Could not open bundle"))?;
    let mut bytes = Vec::new();
    file.take((MAX_EXCHANGE_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .await
        .map_err(|_| Failure::input("Could not read bundle"))?;
    if bytes.len() > MAX_EXCHANGE_BYTES {
        return Err(Failure::input("Bundle exceeds 2 MiB"));
    }
    String::from_utf8(bytes).map_err(|_| Failure::input("Bundle must contain UTF-8 JSON"))
}
pub(super) async fn execute(
    mut args: Args,
    cancellation: CancellationToken,
) -> Result<u8, Failure> {
    if args.database.is_some() || args.workspace.is_some() {
        return Err(Failure::input(
            "Bundle commands do not accept a database or workspace",
        ));
    }
    let (input, profile, report, junit) = match &args.command {
        Command::InspectBundle { input } => (input.clone(), None, None, None),
        Command::RunBundle {
            input,
            profile,
            report,
            junit,
            ..
        } => (input.clone(), Some(*profile), report.clone(), junit.clone()),
        _ => return Err(Failure::input("Invalid bundle command")),
    };
    let content = read(&input).await?;
    let inspection = rustman_application::workflow_bundle::inspect(&content)
        .map_err(|_| Failure::input("Invalid or unsupported workflow bundle"))?;
    let Some(profile) = profile else {
        print_json(
            &serde_json::to_string_pretty(&inspection)
                .map_err(|_| Failure::input("Could not encode bundle inspection"))?,
        )?;
        return Ok(0);
    };
    if profile == 0 || profile > inspection.profiles.len() {
        return Err(Failure::input("Profile number is outside this bundle"));
    }
    use rustman_application::runner::preflight::RequirementKind;
    let requirements = &inspection.profile_inputs[profile - 1];
    if requirements
        .iter()
        .any(|r| !matches!(r.kind, RequirementKind::Variable | RequirementKind::ApiKey))
    {
        return Err(Failure::input(
            "Bundle requires unsupported external configuration; inspect-bundle lists it",
        ));
    }
    if matches!(
        args.command,
        Command::RunBundle {
            inputs_stdin: true,
            ..
        }
    ) {
        args.runtime_inputs = Some(
            rustman_application::runner::inputs::RuntimeInputs::parse(
                &secrets::read_bounded(&cancellation).await?,
            )
            .map_err(|_| Failure::input("Invalid runtime input JSON or bounds"))?,
        );
    } else if requirements.iter().any(|r| r.required) {
        return Err(Failure::input(
            "Bundle requires explicit runtime input; use inspect-bundle and --inputs-stdin",
        ));
    }
    if !args.storage_worker.as_ref().is_some_and(|p| p.is_file()) {
        return Err(Failure::input(
            "Specify a trusted storage-worker executable",
        ));
    }
    outputs::validate_distinct(report.as_deref(), junit.as_deref())?;
    for path in report.iter().chain(junit.iter()) {
        if path.canonicalize().ok() == input.canonicalize().ok() {
            return Err(Failure::input("Report cannot overwrite the input bundle"));
        }
    }
    if cancellation.is_cancelled() {
        return Err(Failure::canceled());
    }
    let directory = tempfile::Builder::new()
        .prefix("rustman-bundle-")
        .tempdir()
        .map_err(|_| Failure::input("Could not create isolated workspace"))?;
    args.database = Some(directory.path().join("workspace.db"));
    let owner = TursoStorageClient::connect(
        args.storage_worker.as_ref().expect("validated worker"),
        args.database.as_ref().expect("isolated database"),
        StorageLimits::default(),
    )
    .await
    .map_err(|_| Failure::input("Could not open isolated storage"))?;
    let result = async {
        let ws = DesktopWorkspace::create(Arc::new(owner.clone()), "Portable workflow".into())
            .await
            .map_err(|_| Failure::input("Could not initialize isolated workspace"))?;
        let grpc = rustman_runner_host::grpc_service();
        let (plan, ids) = ws
            .preview_workflow_import(&content, ConflictPolicy::Reject, Some(&grpc))
            .await
            .map_err(|_| Failure::input("Workflow contains invalid or unsupported requests"))?;
        ws.import_collections(plan)
            .await
            .map_err(|_| Failure::input("Could not import isolated workflow"))?;
        args.workspace = Some(ws.workspace_id());
        args.isolated = true;
        args.command = Command::Run {
            profile: ids[profile - 1],
            report,
            junit,
            secrets_stdin: false,
            inputs_stdin: false,
        };
        validate_paths(&args)?;
        execute_open(&args, &owner, cancellation).await
    }
    .await;
    owner.close().await;
    directory.close().map_err(|_| Failure {
        code: 4,
        message: "Could not remove disposable workflow workspace",
    })?;
    result
}
