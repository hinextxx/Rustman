pub(super) use rustman_infrastructure::export::write_export_file;

pub(crate) fn inspect_request_file(path: &str) -> Result<u64, rustman_application::preparation::ArtifactError> {
    rustman_infrastructure::artifact::inspect_artifact(path, rustman_application::preparation::MAX_ARTIFACT_BYTES)
}
