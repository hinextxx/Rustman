//! Decode the existing simulator configuration types, never a second server engine.
use rustman_domain::runner::{FixtureKind, WorkflowFixture};
use rustman_simulator_api::{SimulatorConfig, SimulatorKind, SimulatorProfile};

pub fn validate_fixtures(fixtures: &[WorkflowFixture]) -> Result<(), String> {
    rustman_domain::runner::validate_fixtures(fixtures)?;
    for fixture in fixtures {
        profile(fixture)?;
    }
    Ok(())
}

pub(super) fn profile(fixture: &WorkflowFixture) -> Result<SimulatorProfile, String> {
    let kind = match fixture.kind {
        FixtureKind::Http => SimulatorKind::Http,
        FixtureKind::Graphql => SimulatorKind::Graphql,
        FixtureKind::Grpc => SimulatorKind::Grpc,
        FixtureKind::Websocket => SimulatorKind::WebSocket,
    };
    let mut profile = SimulatorProfile::loopback(kind);
    if let Some(value) = &fixture.configuration {
        let invalid = |_| "Invalid or unsupported fixture configuration fields".to_string();
        profile.config = match kind {
            SimulatorKind::Http => {
                SimulatorConfig::Http(serde_json::from_value(value.clone()).map_err(invalid)?)
            }
            SimulatorKind::Graphql => {
                SimulatorConfig::Graphql(serde_json::from_value(value.clone()).map_err(invalid)?)
            }
            SimulatorKind::Grpc => {
                SimulatorConfig::Grpc(serde_json::from_value(value.clone()).map_err(invalid)?)
            }
            SimulatorKind::WebSocket => {
                SimulatorConfig::WebSocket(serde_json::from_value(value.clone()).map_err(invalid)?)
            }
            _ => unreachable!(),
        };
    }
    reject_external_configuration(&profile.config)?;
    profile
        .validate()
        .map_err(|_| "Fixture configuration exceeds Local Services limits".to_string())?;
    Ok(profile)
}

fn reject_external_configuration(config: &SimulatorConfig) -> Result<(), String> {
    match config {
        SimulatorConfig::Http(c) if c.tls.is_some() => {
            Err("Portable fixtures cannot reference TLS files".into())
        }
        SimulatorConfig::Grpc(c) if c.tls.is_some() || !c.required_authorization.is_empty() => {
            Err("Portable fixtures cannot reference TLS files or require saved credentials".into())
        }
        SimulatorConfig::Http(_)
        | SimulatorConfig::Graphql(_)
        | SimulatorConfig::Grpc(_)
        | SimulatorConfig::WebSocket(_) => Ok(()),
        _ => Err(
            "Only HTTP, GraphQL, gRPC and WebSocket fixture configurations are supported".into(),
        ),
    }
}

/// Snapshot settings only. The caller never receives a live identity or bind address.
pub fn capture_configuration(profile: &SimulatorProfile) -> Result<serde_json::Value, String> {
    profile
        .validate()
        .map_err(|_| "Invalid Local Services profile")?;
    reject_external_configuration(&profile.config)?;
    let value = match &profile.config {
        SimulatorConfig::Http(c) => serde_json::to_value(c),
        SimulatorConfig::Graphql(c) => serde_json::to_value(c),
        SimulatorConfig::Grpc(c) => serde_json::to_value(c),
        SimulatorConfig::WebSocket(c) => serde_json::to_value(c),
        _ => unreachable!(),
    }
    .map_err(|_| "Could not capture fixture settings")?;
    let kind = match profile.kind {
        SimulatorKind::Http => FixtureKind::Http,
        SimulatorKind::Graphql => FixtureKind::Graphql,
        SimulatorKind::Grpc => FixtureKind::Grpc,
        SimulatorKind::WebSocket => FixtureKind::Websocket,
        _ => return Err("Unsupported workflow fixture protocol".into()),
    };
    validate_fixtures(&[WorkflowFixture {
        kind,
        variable: "FIXTURE_URL".into(),
        configuration: Some(value.clone()),
    }])?;
    Ok(value)
}
