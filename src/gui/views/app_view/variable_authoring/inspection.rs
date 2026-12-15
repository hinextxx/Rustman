//! Frozen variable diagnostics using the same declared inputs as each editor.
use super::*;
use gpui_kit::component::{
    label::Label,
    table::{Column, DataTable, TableDelegate},
};
use rustman_application::{
    domain::request::*,
    environment::{
        inspection::{self, TemplateField},
        DynamicValues,
    },
};

struct InspectionTable(Vec<[String; 5]>);
impl TableDelegate for InspectionTable {
    fn columns_count(&self, _: &App) -> usize {
        5
    }
    fn rows_count(&self, _: &App) -> usize {
        self.0.len()
    }
    fn column(&self, index: usize, _: &App) -> Column {
        let (id, name, width) = [
            ("name", "Name / Field", 210.),
            ("scope", "Source", 140.),
            ("state", "State", 130.),
            ("references", "References", 230.),
            ("result", "Result", 330.),
        ][index];
        Column::new(id, name)
            .width(px(width))
            .resizable(true)
            .movable(false)
    }
    fn render_td(
        &mut self,
        row: usize,
        column: usize,
        _: &mut Window,
        _: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        Label::new(self.0[row][column].chars().take(512).collect::<String>()).text_sm()
    }
}

impl RustmanAppView {
    fn variable_inspection_definition(
        &self,
        endpoint: Endpoint,
        cx: &Context<Self>,
    ) -> Result<RequestDefinition, String> {
        let input = endpoint
            .input(self, cx)
            .ok_or("This endpoint does not resolve templates")?;
        let url = input.read(cx).value().to_string();
        let mut definition = endpoint
            .request_id(self, cx)
            .and_then(|id| {
                self.snapshot
                    .sidebar
                    .requests
                    .iter()
                    .find(|request| request.id == id)
            })
            .map(|request| request.definition.clone())
            .unwrap_or_else(|| {
                RequestDefinition::new(
                    "Current draft",
                    ProtocolDefinition::Http(HttpDefinition::default()),
                )
            });
        definition.variables = endpoint
            .rows(self, cx)
            .into_iter()
            .map(|row| InputRow {
                key: row.key,
                value: row.value,
                enabled: row.enabled,
            })
            .collect();
        let rows = |rows: Vec<KeyValueItem>| {
            rows.into_iter()
                .map(|row| InputRow {
                    key: row.key,
                    value: row.value,
                    enabled: row.enabled,
                })
                .collect::<Vec<_>>()
        };
        match endpoint {
            Endpoint::Rest => {
                let ProtocolDefinition::Http(http) = &mut definition.protocol else {
                    return Ok(RequestDefinition {
                        variables: definition.variables,
                        name: definition.name,
                        protocol: ProtocolDefinition::Http(HttpDefinition {
                            url,
                            ..Default::default()
                        }),
                    });
                };
                http.url = url;
                http.parameters = rows(self.collect_key_value_items(KeyValueKind::Params, cx));
                http.headers = rows(self.collect_key_value_items(KeyValueKind::Headers, cx));
                http.body = self.current_rest_body(cx).into();
                http.auth = rest::request::rest_auth_from_editor(
                    self.rest
                        .auth_type_select
                        .read(cx)
                        .selected_value()
                        .copied(),
                    self.rest.auth_username_input.read(cx).value().as_ref(),
                    self.rest.auth_password_input.read(cx).value().as_ref(),
                    self.rest.auth_bearer_token_input.read(cx).value().as_ref(),
                )
                .into();
            }
            Endpoint::Graphql => {
                let mut graphql = match &definition.protocol {
                    ProtocolDefinition::Graphql(graphql) => graphql.clone(),
                    _ => GraphqlDefinition::default(),
                };
                graphql.url = url;
                graphql.query = self.graphql.query_input.read(cx).value().to_string();
                graphql.variables = self.graphql.variables_input.read(cx).value().to_string();
                graphql.headers =
                    rows(self.collect_key_value_items(KeyValueKind::GraphqlHeaders, cx));
                graphql.auth.enabled = self.graphql.auth_enabled;
                graphql.auth.kind = match self
                    .graphql
                    .auth_type_select
                    .read(cx)
                    .selected_value()
                    .copied()
                {
                    Some("Basic") => HeaderAuthKind::Basic,
                    Some("Bearer") => HeaderAuthKind::Bearer,
                    Some("API Key") => HeaderAuthKind::ApiKey,
                    _ => HeaderAuthKind::None,
                };
                graphql.auth.username = self
                    .graphql
                    .auth_username_input
                    .read(cx)
                    .value()
                    .to_string();
                graphql.auth.password = SecretInput::Known(
                    self.graphql
                        .auth_password_input
                        .read(cx)
                        .value()
                        .to_string(),
                );
                graphql.auth.token =
                    SecretInput::Known(self.graphql.auth_token_input.read(cx).value().to_string());
                definition.protocol = ProtocolDefinition::Graphql(graphql);
            }
            Endpoint::Grpc => {
                definition.protocol = ProtocolDefinition::Grpc(self.grpc.read(cx).capture(cx)?)
            }
            Endpoint::Realtime(_) => {
                definition.protocol = ProtocolDefinition::Http(HttpDefinition {
                    url,
                    ..Default::default()
                })
            }
        }
        Ok(definition)
    }

    pub(in crate::gui::views::app_view::variable_authoring) fn open_variable_inspection(
        &mut self,
        endpoint: Endpoint,
        cx: &mut Context<Self>,
    ) {
        let definition = match self.variable_inspection_definition(endpoint, cx) {
            Ok(definition) => definition,
            Err(error) => {
                self.set_local_error_message(error, cx);
                return;
            }
        };
        let environment = self
            .view
            .selected_environment()
            .and_then(|environment| self.snapshot.environment_documents.get(&environment.id));
        let environment_name = environment
            .map(|environment| environment.value.name.clone())
            .unwrap_or_else(|| "None".into());
        let fields = inspection::request_fields(&definition);
        let fields = if fields.is_empty() {
            vec![TemplateField {
                name: "Endpoint".into(),
                input: endpoint
                    .input(self, cx)
                    .map(|input| input.read(cx).value().to_string())
                    .unwrap_or_default(),
            }]
        } else {
            fields
        };
        let now = chrono::Utc::now();
        let snapshot = match inspection::inspect(
            &definition.variables,
            environment.map(|environment| &environment.value),
            &fields,
            DynamicValues {
                now: now.to_string(),
                timestamp: now.timestamp().to_string(),
                uuid_v4: uuid::Uuid::new_v4().to_string(),
                uuid_v7: uuid::Uuid::now_v7().to_string(),
            },
        ) {
            Ok(snapshot) => snapshot,
            Err(error) => {
                self.set_local_error_message(error, cx);
                return;
            }
        };
        let mut rows = snapshot
            .fields
            .into_iter()
            .filter(|field| !field.references.is_empty())
            .map(|field| {
                [
                    field.field,
                    "Request field".into(),
                    "Template".into(),
                    field.references.join(", "),
                    field.issue.unwrap_or_else(|| "References resolved".into()),
                ]
            })
            .collect::<Vec<_>>();
        rows.extend(snapshot.definitions.into_iter().map(|row| {
            [
                row.name,
                format!("{} #{}", row.scope, row.row),
                row.state.into(),
                row.dependencies.join(", "),
                row.issue.unwrap_or_else(|| {
                    if row.state == "Effective" {
                        "Available"
                    } else {
                        "Not active"
                    }
                    .into()
                }),
            ]
        }));
        self.defer_dialog_open(None, cx, move |window, cx| {
            let table = cx.new(|cx| TableState::new(InspectionTable(rows.clone()), window, cx));
            let environment_name = environment_name.clone();
            window.open_dialog(cx, move |dialog, window, _| {
                let layout = ui_layout::DialogLayout::new(window.viewport_size(), px(1040.));
                layout.frame(dialog).title(tr("Variable context"))
                    .child(layout.pane(px(420.)).gap_2()
                        .child(Label::new(format!("Environment: {environment_name}. Request > environment > dynamic; first enabled definition wins.")).text_sm().whitespace_normal())
                        .child(Label::new("Frozen names and states only. Literal request fields are inspected; scripts, collection defaults, session security and file contents are checked separately on Send. Limited checks do not establish final request validity. Reopen to refresh.").text_sm().whitespace_normal())
                        .child(div().flex_1().min_h_0().min_w_0().overflow_hidden().child(DataTable::new(&table).stripe(false))))
            });
        });
    }
}
