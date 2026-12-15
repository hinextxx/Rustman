mod ui;
use super::*;
use crate::gui::security::{SecurityPreparation, SecurityReply, SecurityResult};
use rustman_application::{
    domain::authentication::HttpSecurity, http_security::PreparedHttpSecurity,
};

impl RustmanAppView {
    pub(super) fn network_security_settings(&self, request_id: &str) -> HttpSecurity {
        self.snapshot
            .sidebar
            .requests
            .iter()
            .find(|r| r.id == request_id)
            .and_then(|r| r.definition.protocol.http_security())
            .cloned()
            .unwrap_or_default()
    }

    pub(super) fn network_context(
        &self,
        request_id: Option<&str>,
    ) -> crate::gui::environment::TemplateContext {
        let context = self.environment_context();
        let rows = request_id
            .and_then(|id| self.snapshot.sidebar.requests.iter().find(|r| r.id == id))
            .map(|r| r.definition.variables.as_slice())
            .unwrap_or_default();
        context.with_precedence(
            rows.iter()
                .filter(|r| r.enabled)
                .map(|r| (r.key.as_str(), r.value.as_str())),
        )
    }

    pub(super) fn prepare_network_security(
        &mut self,
        session_id: SessionId,
        request_id: Option<String>,
        endpoint: (String, Vec<(String, String)>),
        context: crate::gui::environment::TemplateContext,
        cx: &mut Context<Self>,
        complete: impl FnOnce(&mut Self, SecurityResult, &mut Context<Self>) + 'static,
    ) {
        let (url, headers) = endpoint;
        let Some(request_id) = request_id else {
            complete(
                self,
                Ok(PreparedHttpSecurity {
                    url,
                    headers,
                    transport: Default::default(),
                }),
                cx,
            );
            return;
        };
        let (reply, rx) = SecurityReply::channel();
        let attempt = rustman_application::domain::ExecutionId::new();
        if let Err(error) = self.tx.send(GuiIntent::PrepareNetworkSecurity {
            request: SecurityPreparation {
                request_id,
                url,
                headers,
                context,
            },
            reply,
        }) {
            complete(self, Err(error.message().into()), cx);
            return;
        }
        self.protocol
            .security_preparations
            .insert(session_id.clone(), attempt);
        let timer = cx
            .background_executor()
            .timer(std::time::Duration::from_secs(30));
        cx.spawn(async move |this, cx| {
            let result = tokio::select! {
                result = rx => result.unwrap_or_else(|_| Err("Security preparation unavailable".into())),
                _ = timer => Err("Security preparation timed out; retry explicitly".into()),
            };
            let _ = this.update(cx, |this, cx| {
                if this.protocol.security_preparations.get(&session_id) != Some(&attempt) { return; }
                this.protocol.security_preparations.remove(&session_id);
                complete(this, result, cx);
                cx.notify();
            });
        }).detach();
    }
}
