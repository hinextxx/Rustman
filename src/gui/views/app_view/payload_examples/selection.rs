use super::*;

#[derive(Clone, PartialEq, Eq)]
pub(super) enum ExampleChoice {
    Rest(RequestBodyItem),
    Operation(OperationPayload),
}

#[derive(Clone)]
pub(super) enum ExamplesData {
    Rest(PayloadExamples),
    Operation(PayloadExamples<OperationPayload>),
}

impl ExamplesData {
    pub(super) fn entries(&self) -> Vec<(String, ExampleChoice)> {
        match self {
            Self::Rest(data) => data
                .entries
                .iter()
                .map(|entry| {
                    (
                        entry.name.clone(),
                        ExampleChoice::Rest((&entry.body).into()),
                    )
                })
                .collect(),
            Self::Operation(data) => data
                .entries
                .iter()
                .map(|entry| {
                    (
                        entry.name.clone(),
                        ExampleChoice::Operation(entry.body.clone()),
                    )
                })
                .collect(),
        }
    }
    pub(super) fn push(&mut self, name: String, body: ExampleChoice) -> Result<(), String> {
        match (self, body) {
            (Self::Rest(data), ExampleChoice::Rest(body)) => {
                let entry = PayloadExample {
                    name,
                    body: body.into(),
                };
                entry.validate().map_err(|error| error.to_string())?;
                data.entries.push(entry);
            }
            (Self::Operation(data), ExampleChoice::Operation(body)) => {
                let entry = PayloadExample { name, body };
                entry.validate().map_err(|error| error.to_string())?;
                data.entries.push(entry);
            }
            _ => return Err("Request protocol changed".into()),
        }
        Ok(())
    }
    pub(super) fn remove(&mut self, index: usize) {
        match self {
            Self::Rest(data) => {
                data.entries.remove(index);
            }
            Self::Operation(data) => {
                data.entries.remove(index);
            }
        }
    }
}

impl RustmanAppView {
    pub(super) fn example_request_id(&self, cx: &Context<Self>) -> Option<RequestId> {
        match self.active_module {
            AppModule::Rest => self.rest.active_request_id.parse().ok(),
            AppModule::Graphql => self.current_graphql_draft(cx).request_id?.parse().ok(),
            AppModule::Grpc => self.grpc.read(cx).request_id()?.parse().ok(),
            AppModule::Realtime => self.realtime_editor_request_id(self.realtime.mode, cx)?.parse().ok(),
            _ => None,
        }
    }
    pub(super) fn current_example_body(&self, cx: &Context<Self>) -> Result<ExampleChoice, String> {
        match self.active_module {
            AppModule::Rest => Ok(ExampleChoice::Rest(self.current_rest_body(cx))),
            AppModule::Graphql => {
                if self.graphql.is_operation_pending {
                    return Err("Stop the GraphQL operation before changing examples".into());
                }
                let draft = self.current_graphql_draft(cx);
                Ok(ExampleChoice::Operation(OperationPayload::Graphql {
                    query: draft.query,
                    variables: draft.variables,
                    operation_name: draft.operation_name,
                }))
            }
            AppModule::Grpc => self
                .grpc
                .read(cx)
                .example_payload(cx)
                .map(ExampleChoice::Operation),
            AppModule::Realtime => self.current_realtime_payload(cx).map(|payload| ExampleChoice::Operation(OperationPayload::Captured(payload))),
            _ => Err("This module does not support request examples".into()),
        }
    }
    pub(super) fn load_operation_example(
        &mut self,
        payload: &OperationPayload,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        match payload {
            OperationPayload::Captured(payload) if self.active_module == AppModule::Realtime => self.apply_reused_payload(payload, window, cx),
            OperationPayload::Graphql {
                query,
                variables,
                operation_name,
            } if self.active_module == AppModule::Graphql && !self.graphql.is_operation_pending => {
                self.load_graphql_example(query, variables, operation_name, window, cx)
            }
            OperationPayload::Grpc { method, message } if self.active_module == AppModule::Grpc => {
                self.grpc.update(cx, |grpc, cx| {
                    grpc.load_example_message(method, message, window, cx)
                })
            }
            _ => Err("The request is busy or belongs to another protocol".into()),
        }
    }
}
