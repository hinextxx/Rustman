use super::*;
use rustman_application::http_session::{inspect_cookies, CookieAction, HttpSessionInspection};

impl NativeGuiController {
    pub(super) async fn inspect_http_session(
        &mut self,
        id: uuid::Uuid,
        request_id: String,
        variables: Vec<crate::gui::snapshot::KeyValueItem>,
        action: CookieAction,
    ) -> Result<(), String> {
        let cookies = inspect_cookies(&self.http_cookies, action);
        let context = self.inspect_http_context(&request_id, variables).await;
        self.tx
            .send(GuiUpdate::HttpSessionInspection {
                id,
                snapshot: Box::new(HttpSessionInspection { cookies, context }),
            })
            .await
            .map_err(|_| "The GUI is unavailable".into())
    }

    async fn inspect_http_context(
        &self,
        request_id: &str,
        variables: Vec<crate::gui::snapshot::KeyValueItem>,
    ) -> Result<rustman_application::preparation::HttpRequestContext, String> {
        let id = parse_id::<RequestId>(request_id, "request")?;
        let mut definition = self
            .workspace
            .opened_request(id)
            .map_err(storage)?
            .definition;
        definition.variables = input_rows(variables);
        let environment = self
            .workspace
            .capture_environment(dynamic_values())
            .await
            .map_err(storage)?;
        let projection = self.workspace.navigation_projection().await.map_err(storage)?;
        let options = rustman_application::tls::preparation_options(
            &projection.workspace.workspace.value,
            &self.preparation_options,
        );
        let (definition, _) = self.workspace.http_defaults_plan(id).await.map_err(storage)?
            .apply(&definition, environment.clone()).map_err(storage)?;
        rustman_application::preparation::inspect_http_context(&definition, environment, &options)
            .map_err(|error| error.to_string())
    }
}
