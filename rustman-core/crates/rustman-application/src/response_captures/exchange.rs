use super::*;
use crate::response_comparison::ResponseBaseline;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CaptureFile {
    format: String,
    version: u32,
    metadata: CaptureMetadata,
    body_base64: String,
}

/// Private plaintext export. Original ownership is retained, not an import authorization.
pub fn encode_capture_file(capture: &ResponseCapture) -> Result<Vec<u8>, StorageError> {
    capture.validate().map_err(invalid)?;
    let content = encode(&CaptureFile {
        format: "rustman-response-capture".into(),
        version: 1,
        metadata: capture.metadata.clone(),
        body_base64: STANDARD.encode(&capture.body),
    })?;
    if content.len() > MAX_DOCUMENT_BYTES {
        return Err(invalid("Capture exchange exceeds 2 MiB"));
    }
    Ok(content.into_bytes())
}

/// Decode only. This never adopts foreign ownership or inserts a record.
pub fn decode_capture_file(content: &[u8]) -> Result<ResponseCapture, StorageError> {
    if content.len() > MAX_DOCUMENT_BYTES {
        return Err(invalid("Capture exchange exceeds 2 MiB"));
    }
    let file: CaptureFile =
        serde_json::from_slice(content).map_err(|_| StorageError::InvalidDocument)?;
    if file.version != 1 || file.format != "rustman-response-capture" {
        return Err(StorageError::InvalidDocument);
    }
    let body = STANDARD
        .decode(file.body_base64)
        .map_err(|_| StorageError::InvalidDocument)?;
    let capture = ResponseCapture {
        metadata: file.metadata,
        body,
    };
    capture
        .validate()
        .map_err(|_| StorageError::InvalidDocument)?;
    Ok(capture)
}

pub fn comparison_baseline(
    capture: &ResponseCapture,
    workspace: WorkspaceId,
) -> Result<ResponseBaseline, &'static str> {
    capture.validate()?;
    if capture.metadata.workspace != workspace {
        return Err("Capture belongs to another workspace; it was not adopted as a baseline");
    }
    if capture.body.len() > crate::response_comparison::MAX_BODY_BYTES {
        return Err("Text comparison is limited to 64 KiB; no partial baseline was selected");
    }
    let text = std::str::from_utf8(&capture.body).map_err(
        |_| "Binary captures cannot be compared as exact text; export preserves the bytes",
    )?;
    let lines = text
        .split('\n')
        .take(crate::response_comparison::MAX_LINES + 1)
        .map(str::to_owned)
        .collect::<Vec<_>>();
    ResponseBaseline::capture(
        capture.metadata.status,
        &capture.metadata.headers,
        &lines,
        true,
    )
}
