use std::path::Path;

use async_trait::async_trait;
use rustman_application::preparation::{Artifact, ArtifactError, ArtifactReader};
use tokio::io::AsyncReadExt;

#[derive(Default)]
pub struct TokioArtifactReader;

#[async_trait]
impl ArtifactReader for TokioArtifactReader {
    async fn read(&self, path: &str, max_bytes: u64) -> Result<Artifact, ArtifactError> {
        let path = Path::new(path);
        let file_name = path
            .file_name()
            .and_then(|name| name.to_str())
            .filter(|name| !name.is_empty())
            .ok_or(ArtifactError::Unavailable)?
            .to_string();
        // Special files (notably FIFOs) can block Tokio's filesystem worker indefinitely.
        let before = tokio::fs::metadata(path)
            .await
            .map_err(|_| ArtifactError::Unavailable)?;
        validate_metadata(&before, max_bytes)?;
        let file = tokio::fs::File::open(path)
            .await
            .map_err(|_| ArtifactError::Unavailable)?;
        let opened = file.metadata().await.map_err(|_| ArtifactError::Unavailable)?;
        validate_metadata(&opened, max_bytes)?;
        let mut bytes = Vec::new();
        let mut bounded = file.take(max_bytes.saturating_add(1));
        bounded
            .read_to_end(&mut bytes)
            .await
            .map_err(|_| ArtifactError::Unavailable)?;
        if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > max_bytes {
            return Err(ArtifactError::TooLarge { max_bytes });
        }
        let after = bounded.get_ref().metadata().await.map_err(|_| ArtifactError::Unavailable)?;
        // Best-effort mutation detection, not an atomic filesystem snapshot.
        if opened.len() != after.len()
            || opened.modified().ok() != after.modified().ok()
            || after.len() != bytes.len() as u64
        {
            return Err(ArtifactError::Changed);
        }
        Ok(Artifact { file_name, bytes })
    }
}

fn validate_metadata(metadata: &std::fs::Metadata, max_bytes: u64) -> Result<(), ArtifactError> {
    if !metadata.is_file() {
        return Err(ArtifactError::Unavailable);
    }
    if metadata.len() > max_bytes {
        return Err(ArtifactError::TooLarge { max_bytes });
    }
    Ok(())
}

/// Metadata only: callers must still perform bounded preparation immediately before Send.
pub fn inspect_artifact(path: &str, max_bytes: u64) -> Result<u64, ArtifactError> {
    let metadata = std::fs::metadata(path).map_err(|_| ArtifactError::Unavailable)?;
    validate_metadata(&metadata, max_bytes)?;
    Ok(metadata.len())
}
