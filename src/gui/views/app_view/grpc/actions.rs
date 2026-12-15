use super::*;
use crate::gui::security::{SecurityPreparation, SecurityReply};
impl GrpcWorkspace {
    pub(super) fn generate_template(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || !self.message.read(cx).value().trim().is_empty() { return; }
        let Some(path) = self.method.read(cx).selected_value().cloned() else { return; };
        match self.service.template(&self.schema, &path) {
            Ok(template) => {
                self.message.update(cx, |input,cx|input.set_value(template,window,cx));
                self.tab = 0;
                self.status = "Template generated; edit values before calling".into();
                self.schedule_edit(cx);
            }
            Err(error) => self.status = error.user_message(),
        }
        cx.notify();
    }

    pub(super) fn discover(&mut self, cx: &mut Context<Self>) {
        self.begin(true, cx);
    }
    pub(in crate::gui::views::app_view) fn call(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            self.cancel(cx);
        } else {
            self.begin(false, cx);
        }
    }
    fn begin(&mut self, discovery: bool, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        if discovery { self.schema_lifecycle.begin(); }
        let draft = match self.capture(cx) {
            Ok(v) => v,
            Err(e) => {
                if discovery { self.schema_lifecycle.failed(); }
                self.status = e;
                cx.notify();
                return;
            }
        };
        let (config, initial) =
            match if discovery {
                rustman_application::grpc::resolve_connection(&draft, &self.context).map(|config| (config, String::new()))
            } else { rustman_application::grpc::resolve_input(&draft, &self.context) } {
                Ok(v) => v,
                Err(e) => {
                    if discovery { self.schema_lifecycle.failed(); }
                    self.status = e.user_message();
                    cx.notify();
                    return;
                }
            };
        let id = self.id.clone();
        let context = self.context.clone();
        let tx = self.tx.clone();
        if id.is_some() {
            match self
                .update_intent(cx)
                .and_then(|i| tx.send(i).map_err(|e| e.message().into()))
            {
                Ok(()) => {}
                Err(e) => {
                    if discovery { self.schema_lifecycle.failed(); }
                    self.status = e;
                    cx.notify();
                    return;
                }
            }
        }
        self.call_context = Some(self.context.clone().with_limits(
            rustman_application::environment::TemplateLimits {
                output_bytes: MAX_GRPC_MESSAGE_BYTES,
                ..Default::default()
            },
        ));
        self.busy = true;
        self.generation += 1;
        let generation = self.generation;
        self.status = if discovery {
            "Discovering..."
        } else {
            "Calling..."
        }
        .into();
        if !discovery {
            self.clear_response();
        }
        let service = self.service.clone();
        let schema = self.schema.clone();
        let method = draft.method;
        self.job = Some(cx.spawn(async move |this, cx| {
            let mut config = config;
            let preparation = async {
                if let Some(request_id) = id {
                    let (reply, rx) = SecurityReply::channel();
                    tx.send(GuiIntent::PrepareNetworkSecurity {
                        request: SecurityPreparation {
                            request_id,
                            url: config.endpoint.clone(),
                            headers: config.metadata.clone(),
                            context,
                        },
                        reply,
                    })
                    .map_err(|e| e.message().to_string())?;
                    let result = rx
                        .await
                        .map_err(|_| "Security preparation unavailable".to_string())??;
                    if result.transport.http_proxy.is_some()
                        || result.transport.https_proxy.is_some()
                    {
                        return Err(
                            "gRPC proxies are not supported; choose direct transport".into()
                        );
                    }
                    config.endpoint = result.url;
                    config.metadata = result
                        .headers
                        .into_iter()
                        .map(|(k, v)| (k.to_ascii_lowercase(), v))
                        .collect();
                    config.security = result.transport;
                }
                Ok::<_, String>(config)
            };
            let config = match preparation.await {
                Ok(v) => v,
                Err(e) => {
                    let _ = this.update(cx, |this, cx| this.complete(generation, Err(e), cx));
                    return;
                }
            };
            if discovery {
                let result = service.discover(config).await.map_err(|e| e.user_message());
                let _ = this.update(cx, |this, cx| {
                    if this.generation != generation {
                        return;
                    }
                    match result {
                        Ok(schema) => {
                            let removed = this.replace_schema(schema, cx);
                            this.schema_lifecycle.loaded();
                            this.status = if removed { "Selected method was removed; choose a method. Message preserved.".into() } else {
                                format!("Discovered {} methods", this.schema.methods.len()) };
                            this.schedule_edit(cx);
                        }
                        Err(e) => { this.schema_lifecycle.failed(); this.status = e; },
                    };
                    this.busy = false;
                    cx.notify();
                });
                return;
            }
            let (control, mut call) = match service.start(config, schema, method, initial) {
                Ok(v) => v,
                Err(e) => {
                    let _ = this.update(cx, |this, cx| {
                        this.complete(generation, Err(e.user_message()), cx)
                    });
                    return;
                }
            };
            if this
                .update(cx, |this, cx| {
                    if this.generation == generation {
                        this.control = Some(control);
                        cx.notify();
                        true
                    } else {
                        false
                    }
                })
                .ok()
                != Some(true)
            {
                return;
            }
            while let Some(event) = call.events.recv().await {
                if this
                    .update(cx, |this, cx| {
                        if this.generation != generation {
                            return false;
                        }
                        match event {
                            GrpcEvent::Headers(headers) => this.headers = headers,
                            GrpcEvent::Message(message) => this.push_message(message),
                        }
                        cx.notify();
                        true
                    })
                    .ok()
                    != Some(true)
                {
                    return;
                }
            }
            while call.outcome.borrow().is_none() {
                if call.outcome.changed().await.is_err() {
                    break;
                }
            }
            let result = call
                .outcome
                .borrow()
                .clone()
                .ok_or_else(|| "gRPC execution stopped without a result".into());
            let _ = this.update(cx, |this, cx| this.complete(generation, result, cx));
        }));
        cx.notify();
    }
    fn complete(
        &mut self,
        generation: u64,
        result: Result<GrpcOutcome, String>,
        cx: &mut Context<Self>,
    ) {
        if self.generation != generation {
            return;
        }
        self.busy = false;
        if self.schema_lifecycle.is_loading() { self.schema_lifecycle.failed(); }
        self.control.take();
        self.status = match result {
            Ok(outcome) => {
                self.trailers = outcome.trailers;
                format!(
                    "gRPC {} - {} | {} message(s)",
                    outcome.code, outcome.message, self.total_messages
                )
            }
            Err(e) => e,
        };
        cx.notify();
    }
    pub(super) fn send_message(&mut self, cx: &mut Context<Self>) {
        let result = self
            .call_context
            .as_ref()
            .unwrap_or(&self.context)
            .resolve(self.message.read(cx).value().as_ref())
            .map_err(|e| e.to_string())
            .and_then(|json| {
                self.control
                    .as_ref()
                    .ok_or_else(|| "No active stream".to_string())?
                    .send(json)
                    .map_err(|e| e.user_message())
            });
        self.status = match result {
            Ok(()) => "Message queued locally; per-message peer acknowledgement is unavailable".into(),
            Err(e) => e,
        };
        cx.notify();
    }
    pub(super) fn import_proto(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.schema_lifecycle.begin();
        self.status = "Choose proto files...".into();
        cx.notify();
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Import .proto files (select dependencies too)".into()),
        });
        let service = self.service.clone();
        self.generation += 1;
        let generation = self.generation;
        self.job = Some(cx.spawn(async move |this, cx| {
            let paths = match paths.await {
                Ok(Ok(Some(paths))) => paths,
                _ => {
                    let _ = this.update(cx, |this, cx| { if this.generation == generation { this.cancel(cx); } });
                    return;
                },
            };
            let result = cx
                .background_executor()
                .spawn(async move { crate::gui::proto_files::read_proto_files(paths) })
                .await;
            let result = match result {
                Ok(files) => service.import(files).await.map_err(|e| e.user_message()),
                Err(e) => Err(e),
            };
            let _ = this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                match result {
                    Ok(schema) => {
                        let removed = this.replace_schema(schema, cx);
                        this.schema_lifecycle = super::super::schema_lifecycle::SchemaLifecycle::local();
                        this.status = if removed { "Selected method was removed; choose a method. Message preserved." } else { "Proto definitions imported; Save to retain them" }.into();
                        this.schedule_edit(cx);
                    }
                    Err(e) => { this.schema_lifecycle.failed(); this.status = e; },
                }
                this.busy = false;
                cx.notify();
            });
        }));
    }
}
