use super::*;
use rustman_application::domain::{
    CredentialId, authentication::{OAuthConfig, SessionAuthorization},
};

pub(super) struct OAuthJob {
    pub id: ExecutionId,
    pub credential: CredentialId,
    pub cancel: CancellationToken,
}
impl Drop for OAuthJob {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

impl NativeGuiController {
    pub(super) async fn configure_oauth(
        &mut self,
        request_id: String,
        config: OAuthConfig,
        secret: SecretInput,
    ) -> Result<(), String> {
        if self.oauth_job.is_some() {
            return Err(
                "Cancel the active authorization before changing OAuth configuration".into(),
            );
        }
        let session = self.preparation_options.authentication.clone();
        session
            .configure_oauth(config.clone(), secret.value().unwrap_or_default().into())
            .map_err(str::to_string)?;
        let id = config.credential;
        let result = self
            .update_definition(&request_id, |definition| {
                definition.protocol.set_session_authorization(Some(SessionAuthorization::OAuth(config))).map_err(str::to_string)
            })
            .await;
        if result.is_err() {
            session.clear(id);
        } else {
            self.toast("OAuth configuration applied; Client Secret and tokens are session-only")
                .await;
        }
        result
    }
    pub(super) async fn acquire_oauth(
        &mut self,
        request_id: String,
        refresh: bool,
    ) -> Result<(), String> {
        if self.oauth_job.is_some() {
            return Err("Another authorization is pending; cancel it first".into());
        }
        let opened = self
            .workspace
            .opened_request(parse_id(&request_id, "request")?)
            .map_err(storage)?;
        let Some(SessionAuthorization::OAuth(config)) = opened.definition.protocol.session_authorization() else {
            return Err("Configure OAuth before acquiring a token".into());
        };
        let projection = self.workspace.navigation_projection().await.map_err(storage)?;
        let environment = projection.workspace.environments.iter().find(|e| {
            Some(e.value.id) == projection.workspace.workspace.value.selected_environment
        });
        let context = TemplateContext::capture(
            environment
                .into_iter()
                .flat_map(|e| &e.value.entries)
                .filter(|e| e.enabled)
                .map(|e| (e.key.as_str(), e.value.as_str())),
            dynamic_values(),
        )
        .with_precedence(
            opened
                .definition
                .variables
                .iter()
                .filter(|row| row.enabled)
                .map(|row| (row.key.as_str(), row.value.as_str())),
        );
        let options = rustman_application::tls::preparation_options(
            &projection.workspace.workspace.value,
            &self.preparation_options,
        );
        let session = options.authentication.clone();
        let lease = if refresh {
            session.begin_oauth_refresh(&config)
        } else {
            session.begin_oauth(&config)
        }
        .map_err(str::to_string)?;
        let id = ExecutionId::new();
        let cancel = CancellationToken::new();
        self.rx.controls().register_oauth(id, cancel.clone());
        self.oauth_job = Some(OAuthJob {
            id,
            credential: config.credential,
            cancel: cancel.clone(),
        });
        let tx = self.internal_tx.clone();
        let browser = Arc::new(DesktopOAuthBrowser { id, tx: tx.clone() });
        self.tasks.spawn(async move {
            let result = tokio::spawn(async move {
                session
                    .acquire_oauth(
                        lease,
                        context,
                        options,
                        &TokioArtifactReader,
                        &rustman_network::OAuthClient {
                            browser: Some(browser),
                        },
                        cancel,
                    )
                    .await
            })
            .await
            .unwrap_or_else(|_| {
                Err("OAuth worker failed; no automatic retry was attempted".into())
            });
            let _ = tx.send(NativeControllerEvent::OAuth { id, result }).await;
        });
        Ok(())
    }
    pub(super) async fn finish_oauth(&mut self, id: ExecutionId, result: Result<(), String>) {
        if self.oauth_job.as_ref().is_none_or(|job| job.id != id) {
            return;
        }
        self.rx.controls().finish_oauth(id);
        if let Some(job) = self.oauth_job.take() {
            self.preparation_options
                .authentication
                .fail_pending_oauth(job.credential);
        }
        match result {
            Ok(())=>self.toast("OAuth token acquired for this session; Send uses the configured resource origin").await,
            Err(error)=>{self.selection.last_error=Some(error.clone());self.toast(error).await;}
        }
    }
}

struct DesktopOAuthBrowser {
    id: ExecutionId,
    tx: mpsc::Sender<NativeControllerEvent>,
}
#[async_trait::async_trait]
impl rustman_application::protocol::oauth::OAuthBrowser for DesktopOAuthBrowser {
    async fn open(
        &self,
        launch: rustman_application::protocol::oauth::OAuthBrowserLaunch,
    ) -> Result<(), rustman_application::protocol::oauth::OAuthError> {
        self.tx
            .send(NativeControllerEvent::OAuthBrowser {
                id: self.id,
                launch,
            })
            .await
            .map_err(|_| rustman_application::protocol::oauth::OAuthError::Cancelled)
    }
}
