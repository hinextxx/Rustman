use super::Failure;
use rustman_application::{
    authentication::AuthenticationSession,
    domain::{authentication::ApiKeyAuth, CredentialId},
    runner::RunPlan,
};
use serde::Deserialize;
use tokio_util::sync::CancellationToken;
use zeroize::{Zeroize, Zeroizing};
const MAX_INPUT: usize = 256 * 1024;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    credentials: Vec<Credential>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Credential {
    id: CredentialId,
    value: String,
}
impl Drop for Credential {
    fn drop(&mut self) {
        self.value.zeroize();
    }
}
fn apply(
    bytes: &[u8],
    configs: &[ApiKeyAuth],
    session: &AuthenticationSession,
) -> Result<(), Failure> {
    if bytes.len() > MAX_INPUT {
        return Err(Failure::input("Credential input exceeds 256 KiB"));
    }
    let mut input: Input = serde_json::from_slice(bytes)
        .map_err(|_| Failure::input("Invalid credential input JSON"))?;
    if input.credentials.len() > 128 {
        return Err(Failure::input("Too many session credentials"));
    }
    let mut seen = std::collections::HashSet::new();
    for credential in &input.credentials {
        if credential.value.is_empty()
            || credential.value.len() > 16384
            || !seen.insert(credential.id)
            || !configs.iter().any(|c| c.credential == credential.id)
        {
            return Err(Failure::input(
                "Credentials must be unique configured API key IDs with values of 1-16384 bytes",
            ));
        }
    }
    for credential in &mut input.credentials {
        let config = configs
            .iter()
            .find(|c| c.credential == credential.id)
            .expect("validated ID");
        session
            .set_api_key(config.clone(), std::mem::take(&mut credential.value))
            .map_err(Failure::input)?;
    }
    Ok(())
}
pub(super) async fn read_and_apply(
    plan: &RunPlan,
    session: &AuthenticationSession,
    cancellation: &CancellationToken,
) -> Result<(), Failure> {
    let configs = plan
        .api_key_configs()
        .map_err(|_| Failure::input("Saved credential configuration is inconsistent"))?;
    let bytes = read_bounded(cancellation).await?;
    apply(&bytes, &configs, session)
}
pub(super) async fn read_bounded(
    cancellation: &CancellationToken,
) -> Result<Zeroizing<Vec<u8>>, Failure> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    // A detached OS reader does not keep Tokio shutdown waiting on unclosed stdin.
    std::thread::spawn(move || {
        use std::io::Read;
        let mut bytes = Zeroizing::new(Vec::new());
        let result = std::io::stdin()
            .lock()
            .take((MAX_INPUT + 1) as u64)
            .read_to_end(&mut bytes)
            .map(|_| bytes);
        let _ = tx.send(result);
    });
    let bytes = tokio::select! {
        biased;
        ()=cancellation.cancelled()=>return Err(Failure::canceled()),
        result=tokio::time::timeout(std::time::Duration::from_secs(30),rx)=>result.map_err(|_|Failure::input("Credential stdin timed out; close the input stream"))?.map_err(|_|Failure::input("Credential reader unavailable"))?.map_err(|_|Failure::input("Could not read credential stdin"))?,
    };
    Ok(bytes)
}
