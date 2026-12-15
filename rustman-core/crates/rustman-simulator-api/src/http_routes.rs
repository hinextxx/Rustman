//! Preflight uses the same upstream path router as Axum, before any listener binds.
use crate::{HttpRouteConfig, SimulatorError};
use std::collections::HashSet;
const BUILT_INS: &[&str] = &[
    "/health",
    "/echo",
    "/status/{code}",
    "/delay/{milliseconds}",
    "/redirect",
    "/auth/basic",
    "/auth/bearer",
    "/cookies",
    "/cookies/set/{value}",
    "/binary",
];

pub(crate) fn validate_paths(routes: &[HttpRouteConfig]) -> Result<(), SimulatorError> {
    let mut router = matchit::Router::new();
    for path in BUILT_INS {
        router
            .insert(*path, ())
            .map_err(|_| invalid("Invalid built-in HTTP route inventory"))?;
    }
    let mut registered = HashSet::new();
    for route in routes.iter().filter(|r| r.enabled) {
        if BUILT_INS.contains(&route.path.as_str()) {
            return Err(invalid(
                "Configured HTTP routes cannot replace built-in endpoints",
            ));
        }
        if registered.insert(&route.path) {
            router.insert(&route.path, ()).map_err(|_| {
                invalid("HTTP path pattern is malformed or conflicts with another route pattern")
            })?;
        }
    }
    Ok(())
}
pub(crate) fn validate_route(route: &HttpRouteConfig) -> Result<(), SimulatorError> {
    if route.path.chars().any(char::is_whitespace)
        || route.path.chars().any(char::is_control)
        || route
            .path
            .split('/')
            .any(|s| s.starts_with(':') || s.starts_with('*'))
    {
        return Err(invalid(
            "HTTP paths cannot contain whitespace or legacy :name/*name segments; use {name} or {*tail}",
        ));
    }
    let mut router = matchit::Router::new();
    router.insert(&route.path, ()).map_err(|_| {
        invalid("Invalid HTTP path pattern; use literal paths, {name} or a final {*tail}")
    })?;
    for row in route
        .response
        .headers
        .iter()
        .chain(&route.response.conditions.headers)
    {
        if row.enabled {
            http::header::HeaderName::from_bytes(row.name.as_bytes())
                .map_err(|_| invalid("Invalid HTTP response/condition header name"))?;
            http::header::HeaderValue::from_str(&row.value)
                .map_err(|_| invalid("Invalid HTTP response/condition header value"))?;
        }
    }
    Ok(())
}
fn invalid(message: &str) -> SimulatorError {
    SimulatorError::InvalidConfiguration(message.into())
}
