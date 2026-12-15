//! Editable starting points over ordinary HTTP configurations, not a simulation DSL.
use rustman_simulator_api::{
    HttpResponseConfig, HttpRouteConfig, HttpRouteMethod, HttpSequenceExhaustion, HttpSequenceStep,
    HttpServerConfig, SimulatorError,
};

#[derive(Clone, Copy)]
pub enum HttpPreset {
    Json,
    Delayed,
    Error,
    FailureThenSuccess,
}
impl HttpPreset {
    pub const ALL: [Self; 4] = [
        Self::Json,
        Self::Delayed,
        Self::Error,
        Self::FailureThenSuccess,
    ];
    pub const fn label(self) -> &'static str {
        match self {
            Self::Json => "Fixed JSON",
            Self::Delayed => "Delayed JSON",
            Self::Error => "Error response",
            Self::FailureThenSuccess => "Failure then success",
        }
    }
}

pub fn append_http_preset(
    routes: &[HttpRouteConfig],
    preset: HttpPreset,
) -> Result<Vec<HttpRouteConfig>, SimulatorError> {
    let index = (1..=129)
        .find(|index| {
            !routes
                .iter()
                .any(|route| route.path == format!("/api/preset-{index}"))
        })
        .ok_or_else(|| SimulatorError::InvalidConfiguration("No free preset route path".into()))?;
    let mut response = HttpResponseConfig::default();
    match preset {
        HttpPreset::Json => response.body = "{\"ok\":true}".into(),
        HttpPreset::Delayed => {
            response.body = "{\"ok\":true}".into();
            response.delay_ms = 1000;
        }
        HttpPreset::Error => {
            response.status = 503;
            response.body = "{\"error\":\"service unavailable\"}".into();
        }
        HttpPreset::FailureThenSuccess => {
            response.sequence = vec![
                HttpSequenceStep {
                    status: 503,
                    body: "{\"retry\":true}".into(),
                    delay_ms: 0,
                },
                HttpSequenceStep {
                    status: 200,
                    body: "{\"ok\":true}".into(),
                    delay_ms: 0,
                },
            ];
            response.exhaustion = HttpSequenceExhaustion::StopMatching;
        }
    }
    let mut updated = routes.to_vec();
    updated.push(HttpRouteConfig {
        name: format!("{} {index}", preset.label()),
        path: format!("/api/preset-{index}"),
        method: HttpRouteMethod::Get,
        enabled: true,
        response,
    });
    HttpServerConfig {
        tls: None,
        routes: updated.clone(),
    }
    .validate()?;
    Ok(updated)
}
