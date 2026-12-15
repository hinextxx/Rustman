//! Portable fixture authoring is inert; run-owned services provide execution.
use gpui_kit::component::input::{EditorState, Editor};
use super::*;
use rustman_application::domain::runner::{FixtureKind, WorkflowFixture};
use rustman_application::runner::fixtures::validate_fixtures;

struct FixtureRow {
    kind: FixtureKind,
    enabled: bool,
    variable: Entity<InputState>,
    configuration: Entity<EditorState>,
    local: Result<serde_json::Value, String>,
}
struct FixtureEditor {
    rows: Vec<FixtureRow>,
    error: Option<String>,
}
impl FixtureEditor {
    fn new(
        fixtures: &[WorkflowFixture],
        local: Vec<(FixtureKind, Result<serde_json::Value, String>)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let rows = [
            (FixtureKind::Http, "HTTP_URL"),
            (FixtureKind::Graphql, "GRAPHQL_URL"),
            (FixtureKind::Grpc, "GRPC_URL"),
            (FixtureKind::Websocket, "WEBSOCKET_URL"),
        ]
        .into_iter()
        .map(|(kind, name)| {
            let fixture = fixtures.iter().find(|f| f.kind == kind);
            FixtureRow {
                kind,
                enabled: fixture.is_some(),
                variable: cx.new(|cx| {
                    InputState::new(window, cx).default_value(
                        fixture
                            .map(|f| f.variable.clone())
                            .unwrap_or_else(|| name.into()),
                    )
                }),
                configuration: cx.new(|cx| {
                    EditorState::new(window, cx).language("json")
                        .localized_placeholder("Optional service configuration JSON", window, cx)
                        .default_value(
                            fixture
                                .and_then(|f| f.configuration.as_ref())
                                .map(|value| {
                                    serde_json::to_string_pretty(value).unwrap_or_default()
                                })
                                .unwrap_or_default(),
                        )
                }),
                local: local
                    .iter()
                    .find(|(k, _)| *k == kind)
                    .map(|(_, value)| value.clone())
                    .unwrap_or_else(|| Err("Local configuration unavailable".into())),
            }
        })
        .collect();
        Self { rows, error: None }
    }
    fn value(&mut self, cx: &mut Context<Self>) -> Option<Vec<WorkflowFixture>> {
        let result = self
            .rows
            .iter()
            .filter(|row| row.enabled)
            .map(|row| {
                let value = row.configuration.read(cx).value();
                if value.len() > 256 * 1024 {
                    return Err("Fixture input exceeds 256 KiB".to_string());
                }
                Ok(WorkflowFixture {
                    kind: row.kind,
                    variable: row.variable.read(cx).value().trim().into(),
                    configuration: if value.trim().is_empty() {
                        None
                    } else {
                        Some(
                            serde_json::from_str(value.as_ref())
                                .map_err(|_| "Invalid fixture JSON".to_string())?,
                        )
                    },
                })
            })
            .collect::<Result<Vec<_>, String>>()
            .and_then(|fixtures| {
                validate_fixtures(&fixtures)?;
                Ok(fixtures)
            });
        match result {
            Ok(fixtures) => Some(fixtures),
            Err(error) => {
                self.error = Some(error);
                cx.notify();
                None
            }
        }
    }
}
impl Render for FixtureEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .size_full()
            .min_w_0()
            .min_h_0()
            .gap(WORKSPACE_GAP)
            .when_some(self.error.clone(), |v, e| {
                v.child(
                    Label::new(e)
                        .text_color(cx.theme().danger)
                        .whitespace_normal(),
                )
            })
            .child(
                div().flex_1().min_h_0().overflow_y_scrollbar().child(
                    v_flex()
                        .w_full()
                        .gap(WORKSPACE_GAP)
                        .children(self.rows.iter().enumerate().map(|(i, row)| {
                            let title = match row.kind {
                                FixtureKind::Http => "HTTP",
                                FixtureKind::Graphql => "GraphQL",
                                FixtureKind::Grpc => "gRPC",
                                FixtureKind::Websocket => "WebSocket",
                            };
                            v_flex()
                                .w_full()
                                .min_w_0()
                                .gap_2()
                                .child(
                                    h_flex()
                                        .items_center()
                                        .gap_2()
                                        .child(
                                            Checkbox::new(("fixture-enabled", i))
                                                .label(title)
                                                .checked(row.enabled)
                                                .on_click(cx.listener(
                                                    move |this, value, _, cx| {
                                                        this.rows[i].enabled = *value;
                                                        this.error = None;
                                                        cx.notify();
                                                    },
                                                )),
                                        )
                                        .child(
                                            div().flex_1().min_w_0().child(
                                                Input::new(&row.variable)
                                                    .w_full()
                                                    .disabled(!row.enabled),
                                            ),
                                        )
                                        .child(
                                            Button::new(("fixture-copy-service", i))
                                                .small()
                                                .label(tr("Copy service profile"))
                                                .disabled(!row.enabled)
                                                .on_click(cx.listener(
                                                    move |this, _, window, cx| {
                                                        match this.rows[i].local.clone() {
                                                            Ok(value) => {
                                                                this.rows[i].configuration.update(
                                                                    cx,
                                                                    |state, cx| {
                                                                        state.set_value(
                                                                    serde_json::to_string_pretty(
                                                                        &value,
                                                                    )
                                                                    .unwrap_or_default(),
                                                                    window,
                                                                    cx,
                                                                )
                                                                    },
                                                                );
                                                                this.error = None;
                                                            }
                                                            Err(error) => this.error = Some(error),
                                                        }
                                                        cx.notify();
                                                    },
                                                )),
                                        ),
                                )
                                .when(row.enabled, |v| {
                                    v.child(
                                        div().h(px(170.)).min_w_0().child(
                                            Editor::new(&row.configuration).h_full().w_full(),
                                        ),
                                    )
                                })
                        })),
                ),
            )
    }
}
impl RustmanAppView {
    pub(super) fn edit_runner_fixtures(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(r) = self.runner.as_ref() else {
            return;
        };
        let collection = r.catalog.collection;
        let local = [
            (FixtureKind::Http, SimulatorKind::Http),
            (FixtureKind::Graphql, SimulatorKind::Graphql),
            (FixtureKind::Grpc, SimulatorKind::Grpc),
            (FixtureKind::Websocket, SimulatorKind::WebSocket),
        ]
        .into_iter()
        .map(|(kind, service)| {
            (
                kind,
                self.local_service_profile(service, cx).and_then(|profile| {
                    rustman_application::runner::fixtures::capture_configuration(&profile)
                }),
            )
        })
        .collect::<Vec<_>>();
        let editor = cx.new(|cx| FixtureEditor::new(&r.fixtures, local, window, cx));
        let view = cx.entity();
        self.open_deferred_confirmation(cx,move |dialog,window,_|{
            let view=view.clone();let input=editor.clone();
            let layout=ui_layout::DialogLayout::new(window.viewport_size(),px(700.));
            layout.frame(dialog).title(tr("Workflow local fixtures"))
                .child(Label::new("Start only when you click Run; bind 127.0.0.1 on automatic ports. Stop after success, failure or cancellation. Your independent services are untouched.").whitespace_normal())
                .child(layout.pane(px(420.)).child(editor.clone()))
                .child(Label::new("Use {{HTTP_URL}}/health, {{GRAPHQL_URL}} {{GRPC_URL}} and {{WEBSOCKET_URL}} in saved requests. Custom response settings are exported with the profile and may contain private text. TLS files and saved authorization are not portable. Save the profile to retain these choices.").whitespace_normal())
                .confirm().on_ok(move |_,_,cx|{
                    let Some(fixtures)=input.update(cx,|input,cx|input.value(cx)) else {return false;};
                    view.update(cx,|this,cx|{let Some(r)=this.runner.as_mut().filter(|r|r.catalog.collection==collection && r.running.is_none()) else {return false;};r.fixtures=fixtures;cx.notify();true})
                })
        });
    }
}
