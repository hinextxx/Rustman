//! Fixture-only exchange into a fresh workspace, followed by explicit run inputs.
use rustman_application::{
    desktop_workspace::DesktopWorkspace,
    domain::{
        request::industrial::ModbusTransport,
        scenario::{ScenarioProfile, ScenarioSource},
    },
    runner::{
        inputs::{NamedInput, RuntimeInputs},
        scenario::CapturedScenario,
    },
};
use rustman_infrastructure::storage::TursoStorageClient;
use std::{path::Path, sync::Arc};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
pub async fn capture(
    owner: &TursoStorageClient,
    source: &DesktopWorkspace,
    profile: ScenarioProfile,
    root: &Path,
    name: &str,
) -> Result<(CapturedScenario, RuntimeInputs)> {
    if !source
        .scenario_repository()
        .list()
        .await?
        .profiles
        .iter()
        .any(|p| p.id == profile.id)
    {
        source.save_scenario(profile.clone(), None, None).await?;
    }
    let mut packet: serde_json::Value =
        serde_json::from_str(&source.export_scenario_bundle(profile.id, None).await?)?;
    let mut inputs = RuntimeInputs::default();
    for (index, request) in packet["data"]["requests"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .enumerate()
    {
        if let Some(url) = request["definition"]["protocol"]["input"].get_mut("url") {
            let name = format!("ENDPOINT_{}", index + 1);
            inputs.variables.push(NamedInput {
                name: name.clone(),
                value: url.as_str().ok_or("Expected URL")?.into(),
            });
            *url = format!("{{{{{name}}}}}").into();
        }
    }
    let mut portable: ScenarioProfile = serde_json::from_value(packet["profile"].clone())?;
    for (index, step) in portable.steps.iter_mut().enumerate() {
        let name = format!("HOST_{}", index + 1);
        match (&mut step.source, &profile.steps[index].source) {
            (ScenarioSource::ModbusRead(p), ScenarioSource::ModbusRead(original)) => {
                if p.transport == ModbusTransport::Rtu {
                    let name = format!("SERIAL_{}", index + 1);
                    inputs.variables.push(NamedInput {
                        name: name.clone(),
                        value: original.serial.device.clone(),
                    });
                    p.serial.device = format!("{{{{{name}}}}}");
                } else {
                    inputs.variables.push(NamedInput {
                        name: name.clone(),
                        value: original.host.clone(),
                    });
                    p.host = format!("{{{{{name}}}}}");
                    p.port = 502;
                }
            }
            (ScenarioSource::OpcUa(p), ScenarioSource::OpcUa(original)) => {
                inputs.variables.push(NamedInput {
                    name: name.clone(),
                    value: original.host.clone(),
                });
                p.host = format!("{{{{{name}}}}}");
                p.port = 4840;
                for (suffix, value) in [
                    ("PKI", &original.security.pki_dir),
                    ("CERTIFICATE", &original.security.certificate_path),
                    ("PRIVATE_KEY", &original.security.private_key_path),
                ] {
                    if !value.is_empty() {
                        inputs.variables.push(NamedInput {
                            name: format!("OPCUA_{}_{suffix}", index + 1),
                            value: value.clone(),
                        });
                    }
                }
            }
            _ => {}
        }
    }
    packet["profile"] = serde_json::to_value(&portable)?;
    let text = serde_json::to_string_pretty(&packet)?;
    assert!(
        !text.contains(root.to_str().unwrap()),
        "Local fixture paths leaked"
    );
    let directory = root.join("examples");
    tokio::fs::create_dir_all(&directory).await?;
    tokio::fs::write(directory.join(format!("{name}.scenario.json")), &text).await?;
    let imported =
        DesktopWorkspace::create(Arc::new(owner.clone()), format!("Imported {name}")).await?;
    assert!(imported.projection().await?.workspace.requests.is_empty());
    let preview = imported
        .preview_scenario_import(&text, None)
        .await
        .map_err(|e| format!("{name}: preview: {e}"))?;
    imported
        .import_collections(preview)
        .await
        .map_err(|e| format!("{name}: apply: {e}"))?;
    let mut configured = imported
        .scenario_repository()
        .list()
        .await
        .map_err(|e| format!("{name}: reload: {e}"))?
        .profiles
        .remove(0);
    // Port DTOs are numbers, not templates. Explicitly configure fixture ports after import.
    for (index, step) in configured.steps.iter_mut().enumerate() {
        match (&mut step.source, &profile.steps[index].source) {
            (ScenarioSource::ModbusRead(p), ScenarioSource::ModbusRead(original)) => {
                p.port = original.port
            }
            (ScenarioSource::OpcUa(p), ScenarioSource::OpcUa(original)) => p.port = original.port,
            _ => {}
        }
    }
    let captured = imported
        .capture_scenario(configured, None)
        .await
        .map_err(|e| format!("{name}: capture: {e}"))?;
    captured.review(&Default::default())?;
    Ok((captured, inputs))
}
