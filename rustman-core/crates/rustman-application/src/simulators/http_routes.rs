//! Reviewed route draft changes; no profile save or service start is performed here.
use rustman_simulator_api::{HttpRouteConfig, HttpServerConfig, SimulatorError};

#[derive(Clone, Copy)]
pub enum RouteAction {
    Duplicate,
    MoveUp,
    MoveDown,
    Delete,
}
impl RouteAction {
    pub fn label(self) -> &'static str {
        match self {
            Self::Duplicate => "Duplicate route",
            Self::MoveUp => "Move route up",
            Self::MoveDown => "Move route down",
            Self::Delete => "Delete route",
        }
    }
}
#[derive(Clone)]
pub struct RouteEditPlan {
    before: Vec<HttpRouteConfig>,
    after: Vec<HttpRouteConfig>,
    selected: Option<usize>,
    pub summary: String,
}
impl std::fmt::Debug for RouteEditPlan {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RouteEditPlan")
            .field("routes", &self.after.len())
            .finish_non_exhaustive()
    }
}
impl RouteEditPlan {
    pub fn apply(
        &self,
        current: &[HttpRouteConfig],
    ) -> Result<(Vec<HttpRouteConfig>, Option<usize>), SimulatorError> {
        if current != self.before {
            return Err(invalid(
                "Route configuration changed; close and review again",
            ));
        }
        validate(&self.after)?;
        Ok((self.after.clone(), self.selected))
    }
}
pub fn review_route_edit(
    routes: &[HttpRouteConfig],
    index: usize,
    action: RouteAction,
) -> Result<RouteEditPlan, SimulatorError> {
    let route = routes
        .get(index)
        .ok_or_else(|| invalid("Selected HTTP route is unavailable"))?;
    let mut after = routes.to_vec();
    let (selected, summary) = match action {
        RouteAction::Duplicate => {
            let mut copy = route.clone();
            copy.name = copy_name(routes, &route.name)?;
            copy.enabled = false;
            after.insert(index + 1, copy);
            (
                Some(index + 1),
                format!(
                    "Copy route {} after its source. The copy is disabled so it cannot shadow or conflict with an active candidate. Response, conditions and sequence are preserved. Edit its match before enabling.",
                    index + 1
                ),
            )
        }
        RouteAction::MoveUp | RouteAction::MoveDown => {
            let next = if matches!(action, RouteAction::MoveUp) {
                index.checked_sub(1)
            } else {
                index.checked_add(1).filter(|i| *i < routes.len())
            }
            .ok_or_else(|| invalid("Route cannot move beyond the list boundary"))?;
            after.swap(index, next);
            (
                Some(next),
                format!(
                    "Move route {} to position {}. Candidates with the same path/method are evaluated top to bottom; unconditional fallback stays last. Across different paths, the upstream router determines specificity, not list order.",
                    index + 1,
                    next + 1
                ),
            )
        }
        RouteAction::Delete => {
            after.remove(index);
            (
                (!after.is_empty()).then(|| index.min(after.len() - 1)),
                format!(
                    "Remove route {} and its response sequence from the current configuration draft. Other routes and running services are not changed.",
                    index + 1
                ),
            )
        }
    };
    // Reordering may repair a draft whose conditional route follows its fallback.
    // Validate the complete result, never an intermediate editor/list combination.
    validate(&after)?;
    Ok(RouteEditPlan {
        before: routes.to_vec(),
        after,
        selected,
        summary,
    })
}
fn copy_name(routes: &[HttpRouteConfig], name: &str) -> Result<String, SimulatorError> {
    for n in 1..=129 {
        let suffix = format!(" copy {n}");
        let mut end = name.len().min(128 - suffix.len());
        while !name.is_char_boundary(end) {
            end -= 1;
        }
        let candidate = format!("{}{suffix}", &name[..end]);
        if !routes.iter().any(|r| r.name == candidate) {
            return Ok(candidate);
        }
    }
    Err(invalid("No available duplicate route name"))
}
fn validate(routes: &[HttpRouteConfig]) -> Result<(), SimulatorError> {
    HttpServerConfig {
        tls: None,
        routes: routes.to_vec(),
    }
    .validate()
}
fn invalid(message: &str) -> SimulatorError {
    SimulatorError::InvalidConfiguration(message.into())
}
