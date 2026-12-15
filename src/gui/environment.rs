use chrono::Utc;
use uuid::Uuid;

pub use rustman_application::environment::TemplateContext;
use rustman_application::environment::DynamicValues;

pub fn capture_environment<'a>(
    variables: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> TemplateContext {
    let now = Utc::now();
    TemplateContext::capture(
        variables,
        DynamicValues {
            now: now.to_string(),
            timestamp: now.timestamp().to_string(),
            uuid_v4: Uuid::new_v4().to_string(),
            uuid_v7: Uuid::now_v7().to_string(),
        },
    )
}
