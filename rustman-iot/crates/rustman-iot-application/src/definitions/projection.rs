//! Stable identity projection; filtering never changes definitions or selection.
use super::PointDefinition;

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub enum EnabledFilter {
    #[default]
    All,
    Enabled,
    Disabled,
}

#[derive(Clone, Default)]
pub struct Filter {
    pub query: String,
    pub enabled: EnabledFilter,
}

impl Filter {
    #[must_use]
    pub fn ids(&self, points: &[PointDefinition]) -> Vec<String> {
        let query = self.query.trim().to_lowercase();
        points.iter().filter(|point| {
            let enabled = match self.enabled {
                EnabledFilter::All => true,
                EnabledFilter::Enabled => point.enabled,
                EnabledFilter::Disabled => !point.enabled,
            };
            enabled && (query.is_empty() || [&point.name, &point.device_id, &point.target, &point.data_type]
                .into_iter().any(|field| field.to_lowercase().contains(&query)))
        }).map(|point| point.id.clone()).collect()
    }
}
