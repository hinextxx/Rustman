//! Finite metadata qualification; no unit cases, socket execution or user workspace.
use anyhow::{ensure, Result};
use rustman_application::catalog_search::{endpoint_label, Metadata, Query, MAX_ENTRIES, MAX_RESULTS};
use std::{path::PathBuf, time::Instant};

fn main() -> Result<()> {
    let root = PathBuf::from(std::env::var("RUSTMAN_ACCEPTANCE_ROOT")?)
        .join(format!("catalog-search-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root)?;
    let start = Instant::now();
    let entries = (0..MAX_ENTRIES).map(|index| Metadata::new(
        "Shared name", &format!("Collection {index} / Devices"), "HTTP GET",
        &format!("https://username:password@fixture.invalid:{}/read?token=secret#private", 10000 + index),
    )).collect::<Vec<_>>();
    let build_ms = start.elapsed().as_millis();
    let start = Instant::now();
    let query = Query::parse("protocol:http path:9999 endpoint:19999").map_err(anyhow::Error::msg)?;
    ensure!(entries.iter().enumerate().filter(|(_, entry)| query.matches(entry)).map(|(i, _)| i).collect::<Vec<_>>() == vec![9999]);
    let search_us = start.elapsed().as_micros();
    for secret in ["username", "password", "token", "secret", "private"] {
        let query = Query::parse(secret).map_err(anyhow::Error::msg)?;
        ensure!(entries.iter().all(|entry| !query.matches(entry)));
    }
    let all = Query::parse("Shared name").map_err(anyhow::Error::msg)?;
    ensure!(entries.iter().filter(|entry| all.matches(entry)).count() == MAX_ENTRIES);
    ensure!(entries.iter().filter(|entry| all.matches(entry)).take(MAX_RESULTS).count() == 100);
    ensure!(Query::parse("endpoint:").is_err() && Query::parse(&"a".repeat(257)).is_err());
    ensure!(endpoint_label("https://user:secret@[::1]:443/path?q=secret#token") == "https://[::1]/path");
    ensure!(endpoint_label("/dev/cu.fixture") == "/dev/cu.fixture");
    ensure!(endpoint_label("COM3") == "COM3");
    ensure!(!endpoint_label("https://{{host}}/secret?token=hidden").contains("secret"));
    let previous = Metadata::new("Old name", "Folder A", "MQTT", "mqtt://localhost:1883");
    let updated = Metadata::new("New name", "Folder B", "MQTT", "mqtt://localhost:1884");
    let old = Query::parse("path:A endpoint:1883").map_err(anyhow::Error::msg)?;
    ensure!(old.matches(&previous) && !old.matches(&updated));
    std::fs::write(root.join("evidence.json"), serde_json::to_vec_pretty(&serde_json::json!({
        "entries": entries.len(), "max_results": MAX_RESULTS, "build_ms": build_ms,
        "search_us": search_us, "qualified": ["same-name disambiguation", "protocol/path/endpoint filters", "userinfo/query/fragment exclusion", "bounded query", "explicit snapshot refresh"],
        "native_navigation": "pending", "network_execution": false,
    }))?)?;
    println!("Metadata search passed: {}", root.display());
    Ok(())
}
