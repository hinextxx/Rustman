//! One finite reply-withholding SET relay for native cancellation acceptance.
use super::*;

pub(crate) async fn run(endpoint: &str, root: PathBuf, pid: u32) -> Result<(), Error> {
    let (mut peer, driver) = fixture(endpoint, pid).await?;
    let key = b"native:uncertain";
    let value = b"applied-before-cancel";
    let expected = redis::cmd("SET").arg(key).arg(value).arg("NX").arg("KEEPTTL").get_packed_command();
    let relay = publication::Relay::with_deadline(endpoint, expected, Duration::from_secs(600)).await?;
    std::fs::write(root.join("write-relay-ready.json"), serde_json::to_vec_pretty(&json!({
        "endpoint":relay.endpoint, "key":"native:uncertain", "value":"applied-before-cancel",
        "condition":"NX", "expiry":"KEEPTTL", "scope":"Finite fixture, not native acceptance"
    }))?)?;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(590);
    let mut observed = false;
    while !relay.finished() {
        if !observed && relay.withheld.load(Ordering::Acquire) && get(&mut peer, key).await? == Some(value.to_vec()) {
            observed = true;
            std::fs::write(root.join("write-applied.json"), br#"{"applied":true,"reply_withheld":true}"#)?;
        }
        if root.join("stop-native").exists() || tokio::time::Instant::now() >= deadline {
            relay.abort().await;
            driver.close().await;
            return Err("Native relay stopped before its client closed".into());
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    relay.close().await?;
    assert!(observed, "Native relay was not used for the expected SET");
    assert_eq!(get(&mut peer, key).await?, Some(value.to_vec()));
    driver.close().await;
    drop(peer);
    std::fs::write(root.join("write-relay-result.json"), br#"{"status":"passed","applied":true,"client_closed":true,"scope":"Fixture only; native outcome needs UI observation"}"#)?;
    Ok(())
}
