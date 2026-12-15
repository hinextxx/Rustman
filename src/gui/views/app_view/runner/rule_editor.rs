//! Native form and advanced JSON share one typed rule model.
use gpui_kit::component::input::{EditorState, Editor};
use super::*;
use gpui_kit::component::{
    form::{field, h_form},
    input::InputEvent,
    select::SelectEvent,
};
use rustman_application::domain::runner_rules::{Assertion, Extractor, NumericCheck, NumericComparison, ScalarType, StepRules, TextComparison, MAX_RULES};

struct RuleRow {
    kind: Entity<SelectState<Vec<&'static str>>>,
    pointer: Entity<InputState>,
    value: Entity<InputState>,
    boolean: Entity<SelectState<Vec<&'static str>>>,
    _subscriptions: Vec<Subscription>,
}

pub(super) struct RuleEditor {
    protocol: rustman_application::runner::RunProtocol,
    rows: Vec<RuleRow>,
    json: Entity<EditorState>,
    advanced: bool,
    business_only: bool,
    original: StepRules,
    error: Option<String>,
    _subscription: Subscription,
}
impl RuleEditor {
    pub(super) fn new(
        protocol: rustman_application::runner::RunProtocol,
        rules: StepRules,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let json = cx.new(|cx| {
            EditorState::new(window, cx).language("json")
                .default_value(serde_json::to_string_pretty(&rules).unwrap())
        });
        let subscription = cx.subscribe(&json, |this, _, _: &InputEvent, cx| {
            this.error = None;
            cx.notify();
        });
        let mut editor = Self {
            protocol,
            rows: vec![],
            json,
            advanced: false,
            business_only: false,
            original: rules.clone(),
            error: None,
            _subscription: subscription,
        };
        editor.populate(&rules, window, cx);
        editor
    }
    pub(super) fn business(protocol: rustman_application::runner::RunProtocol, rules: StepRules, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut editor = Self::new(protocol, rules.clone(), window, cx);
        editor.business_only = true;
        editor.populate(&rules, window, cx);
        editor
    }
    fn add(
        &mut self,
        kind: &'static str,
        pointer: String,
        value: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut kinds = match self.protocol {
            rustman_application::runner::RunProtocol::Sse | rustman_application::runner::RunProtocol::SocketIo | rustman_application::runner::RunProtocol::Industrial | rustman_application::runner::RunProtocol::Serial | rustman_application::runner::RunProtocol::Tcp | rustman_application::runner::RunProtocol::Udp | rustman_application::runner::RunProtocol::Coap => vec!["Exists", "Equals", "Extract"],
            rustman_application::runner::RunProtocol::Mqtt => vec!["MQTT Publish", "MQTT Round Trip", "Exists", "Equals", "Extract"],
            rustman_application::runner::RunProtocol::WebSocket => vec!["WebSocket echo", "Exists", "Equals", "Extract"],
            _ => vec!["Status", "Exists", "Equals", "Extract"],
        };
        kinds.extend(["Equals string", "Equals number", "Equals boolean", "Equals null",
            "Number =", "Number <", "Number <=", "Number >", "Number >=",
            "Text equals", "Text contains", "Text starts with", "Text ends with",
            "Variable string", "Variable number", "Variable boolean", "Number", "Typed assertion"]);
        if self.business_only { kinds.retain(|k| !matches!(*k, "MQTT Publish" | "MQTT Round Trip" | "WebSocket echo")); }
        if !kinds.contains(&kind) { kinds.push(kind); }
        let index = kinds.iter().position(|k| *k == kind).unwrap();
        let kind =
            cx.new(|cx| SelectState::new(kinds, Some(IndexPath::default().row(index)), window, cx));
        let pointer = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("/data/id")
                .default_value(pointer)
        });
        let boolean_index = match value.as_str() { "true" => Some(0), "false" => Some(1), _ => None };
        let boolean = cx.new(|cx| SelectState::new(vec!["true", "false"], boolean_index.map(IndexPath::new), window, cx));
        let value = cx.new(|cx| InputState::new(window, cx).default_value(value));
        let subscriptions = vec![
            cx.subscribe(&boolean, |this, _, _: &SelectEvent<Vec<&'static str>>, cx| { this.error = None; cx.notify(); }),
            cx.subscribe(&kind, |this, _, _: &SelectEvent<Vec<&'static str>>, cx| {
                this.error = None;
                cx.notify();
            }),
            cx.subscribe(&pointer, |this, _, _: &InputEvent, cx| {
                this.error = None;
                cx.notify();
            }),
            cx.subscribe(&value, |this, _, _: &InputEvent, cx| {
                this.error = None;
                cx.notify();
            }),
        ];
        self.rows.push(RuleRow {
            kind,
            pointer,
            value,
            boolean,
            _subscriptions: subscriptions,
        });
        cx.notify();
    }
    fn populate(&mut self, rules: &StepRules, window: &mut Window, cx: &mut Context<Self>) {
        self.rows.clear();
        for assertion in &rules.assertions {
            let (kind, pointer, value) = match assertion {
                Assertion::MqttPublish => ("MQTT Publish", String::new(), String::new()),
                Assertion::MqttRoundTrip => ("MQTT Round Trip", String::new(), String::new()),
                Assertion::WebsocketEcho => ("WebSocket echo", String::new(), String::new()),
                Assertion::Status { code } => ("Status", String::new(), code.to_string()),
                Assertion::Exists { pointer } => ("Exists", pointer.clone(), String::new()),
                Assertion::Equals { pointer, value } => match value {
                    serde_json::Value::String(v) => ("Equals string", pointer.clone(), v.clone()),
                    serde_json::Value::Number(v) => ("Equals number", pointer.clone(), v.to_string()),
                    serde_json::Value::Bool(v) => ("Equals boolean", pointer.clone(), v.to_string()),
                    serde_json::Value::Null => ("Equals null", pointer.clone(), String::new()),
                    _ => ("Equals", pointer.clone(), value.to_string()),
                },
                Assertion::Number { pointer, check: NumericCheck::Compare { comparison, value } } => (
                    match comparison { NumericComparison::Equals => "Number =", NumericComparison::Less => "Number <",
                        NumericComparison::LessOrEqual => "Number <=", NumericComparison::Greater => "Number >", NumericComparison::GreaterOrEqual => "Number >=" },
                    pointer.clone(), value.to_string()),
                Assertion::Text { pointer: Some(pointer), .. } if pointer.is_empty() => ("Typed assertion", String::new(), serde_json::to_string(assertion).unwrap()),
                Assertion::Text { pointer, comparison, value } => (
                    match comparison { TextComparison::Equals => "Text equals", TextComparison::Contains => "Text contains",
                        TextComparison::StartsWith => "Text starts with", TextComparison::EndsWith => "Text ends with" },
                    pointer.clone().unwrap_or_default(), value.clone()),
                Assertion::EqualsVariable { pointer, variable, value_type } => (
                    match value_type { ScalarType::String => "Variable string", ScalarType::Number => "Variable number", ScalarType::Boolean => "Variable boolean" },
                    pointer.clone(), variable.clone()),
                Assertion::Number { pointer, check } => ("Number", pointer.clone(), serde_json::to_string(check).unwrap()),
                _ => ("Typed assertion", String::new(), serde_json::to_string(assertion).unwrap()),
            };
            self.add(kind, pointer, value, window, cx);
        }
        for extractor in &rules.extractors {
            self.add(
                "Extract",
                extractor.pointer.clone(),
                extractor.variable.clone(),
                window,
                cx,
            );
        }
    }
    pub(super) fn value(&self, cx: &App) -> Result<StepRules, String> {
        let rules = self.parse_value(cx)?;
        if self.business_only {
            rules.validate()?;
            if rules.assertions.iter().any(|a| matches!(a, Assertion::MqttPublish | Assertion::MqttRoundTrip | Assertion::WebsocketEcho)) {
                return Err("Choose the step action separately from business assertions".into());
            }
        } else {
            rustman_application::runner::preflight::validate_rules(self.protocol, &rules)?;
        }
        Ok(rules)
    }
    fn parse_value(&self, cx: &App) -> Result<StepRules, String> {
        if self.advanced {
            return super::rules::parse_rules(&self.json.read(cx).value());
        }
        let rows = self
            .rows
            .iter()
            .map(|r| {
                (
                    r.kind
                        .read(cx)
                        .selected_value()
                        .copied()
                        .unwrap_or("Status")
                        .to_string(),
                    r.pointer.read(cx).value().to_string(),
                    if r.kind.read(cx).selected_value() == Some(&"Equals boolean") {
                        r.boolean.read(cx).selected_value().copied().unwrap_or("").to_string()
                    } else { r.value.read(cx).value().to_string() },
                )
            })
            .collect::<Vec<_>>();
        visual_rules(&rows)
    }
    pub(super) fn validated(&mut self, cx: &mut Context<Self>) -> Option<StepRules> {
        match self.value(cx) {
            Ok(rules) => Some(rules),
            Err(error) => {
                self.error = Some(error);
                cx.notify();
                None
            }
        }
    }
    fn switch(&mut self, advanced: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.advanced == advanced {
            return;
        }
        let Some(rules) = self.validated(cx) else {
            return;
        };
        if advanced {
            self.json.update(cx, |input, cx| {
                input.set_value(serde_json::to_string_pretty(&rules).unwrap(), window, cx)
            });
        } else {
            self.populate(&rules, window, cx);
        }
        self.advanced = advanced;
        cx.notify();
    }
}
impl Render for RuleEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dirty = self.value(cx).map_or(true, |rules| rules != self.original);
        v_flex()
            .size_full()
            .min_h_0()
            .gap_2()
            .child(
                h_flex()
                    .items_center()
                    .gap_2()
                    .child(
                        Button::new("rules-visual")
                            .label(tr("Visual"))
                            .selected(!self.advanced)
                            .on_click(
                                cx.listener(|this, _, window, cx| this.switch(false, window, cx)),
                            ),
                    )
                    .child(
                        Button::new("rules-json")
                            .label("JSON")
                            .selected(self.advanced)
                            .on_click(
                                cx.listener(|this, _, window, cx| this.switch(true, window, cx)),
                            ),
                    )
                    .child(
                        Label::new(if dirty {
                            "Unsaved changes"
                        } else {
                            "No changes"
                        })
                        .text_sm(),
                    ),
            )
            .when(self.advanced, |view| {
                view.child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .child(Editor::new(&self.json).h_full()),
                )
            })
            .when(!self.advanced, |view| {
                view.child(
                    v_flex()
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scrollbar()
                        .gap(WORKSPACE_GAP)
                        .children(self.rows.iter().enumerate().map(|(index, row)| {
                            let kind = row
                                .kind
                                .read(cx)
                                .selected_value()
                                .copied()
                                .unwrap_or("Status");
                            let draft = vec![(
                                kind.to_string(),
                                row.pointer.read(cx).value().to_string(),
                                if kind == "Equals boolean" { row.boolean.read(cx).selected_value().copied().unwrap_or("").to_string() }
                                else { row.value.read(cx).value().to_string() },
                            )];
                            let error = visual_rules(&draft).err();
                            v_flex()
                                .w_full()
                                .min_w_0()
                                .flex_shrink_0()
                                .gap_1()
                                .pb_2()
                                .border_b_1()
                                .border_color(cx.theme().border)
                                .child(
                                    h_flex()
                                        .items_center()
                                        .gap_2()
                                        .child(Label::new(format!("{}", index + 1)).w(px(24.)))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .h(ui_layout::FORM_CONTROL_HEIGHT)
                                                .child(Select::new(&row.kind).w_full()),
                                        )
                                        .child(
                                            Button::new(("rule-remove", index))
                                                .ghost()
                                                .icon(IconName::Delete)
                                                .accessibility_label(tr("Remove rule")).tooltip(tr("Remove rule"))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.rows.remove(index);
                                                    cx.notify();
                                                })),
                                        ),
                                )
                                .child(
                                    h_form()
                                        .label_width(px(110.))
                                        .w_full()
                                        .when(
                                            !matches!(kind, "Status" | "WebSocket echo" | "MQTT Publish" | "MQTT Round Trip" | "Typed assertion"),
                                            |form| {
                                                form.child(
                                                    field()
                                                        .label(tr("JSON Pointer"))
                                                        .child(Input::new(&row.pointer).w_full()),
                                                )
                                            },
                                        )
                                        .when(
                                            !matches!(kind, "Exists" | "Equals null" | "WebSocket echo" | "MQTT Publish" | "MQTT Round Trip"),
                                            |form| {
                                                form.child(
                                                    field()
                                                        .label(match kind {
                                                            "Status" => "Status code",
                                                            "Extract" | "Variable string" | "Variable number" | "Variable boolean" => "Variable name",
                                                            "Equals string" | "Text equals" | "Text contains" | "Text starts with" | "Text ends with" => "Literal text",
                                                            "Equals boolean" => "true / false",
                                                            "Equals number" | "Number =" | "Number <" | "Number <=" | "Number >" | "Number >=" => "Number",
                                                            "Number" => "Numeric check",
                                                            "Typed assertion" => "Assertion JSON",
                                                            _ => "Expected JSON",
                                                        })
                                                        .when(kind == "Equals boolean", |f| f.child(Select::new(&row.boolean).w_full()))
                                                        .when(kind != "Equals boolean", |f| f.child(Input::new(&row.value).w_full())),
                                                )
                                            },
                                        ),
                                )
                                .when_some(error, |view, error| {
                                    view.child(
                                        Label::new(error)
                                            .text_xs()
                                            .text_color(cx.theme().danger)
                                            .whitespace_normal(),
                                    )
                                })
                        }))
                        .child(
                            Button::new("rule-add")
                                .label(tr("Add rule"))
                                .icon(IconName::Plus)
                                .disabled(self.rows.len() >= MAX_RULES * 2)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.add(
                                        if this.business_only { "Exists" } else { match this.protocol {
                                            rustman_application::runner::RunProtocol::WebSocket => "WebSocket echo",
                                            rustman_application::runner::RunProtocol::Mqtt => {
                                                if this.rows.is_empty() { "MQTT Publish" } else { "Exists" }
                                            }
                                            _ => "Status",
                                        } },
                                        String::new(),
                                        "200".into(),
                                        window,
                                        cx,
                                    )
                                })),
                        ),
                )
            })
            .when_some(self.error.clone(), |view, error| {
                view.child(
                    Label::new(error)
                        .text_sm()
                        .text_color(cx.theme().danger)
                        .whitespace_normal(),
                )
            })
    }
}

fn visual_rules(rows: &[(String, String, String)]) -> Result<StepRules, String> {
    let mut rules = StepRules::default();
    for (index, (kind, pointer, value)) in rows.iter().enumerate() {
        match kind.as_str() {
            "WebSocket echo" => rules.assertions.push(Assertion::WebsocketEcho),
            "MQTT Publish" => rules.assertions.push(Assertion::MqttPublish),
            "MQTT Round Trip" => rules.assertions.push(Assertion::MqttRoundTrip),
            "Status" => rules.assertions.push(Assertion::Status {
                code: value
                    .parse()
                    .map_err(|_| format!("Rule {}: enter a numeric status code", index + 1))?,
            }),
            "Exists" => rules.assertions.push(Assertion::Exists {
                pointer: pointer.clone(),
            }),
            "Equals" => rules.assertions.push(Assertion::Equals {
                pointer: pointer.clone(),
                value: serde_json::from_str(value).map_err(|_| {
                    format!(
                        "Rule {}: expected value must be JSON; quote strings",
                        index + 1
                    )
                })?,
            }),
            "Equals string" | "Equals number" | "Equals boolean" | "Equals null" => {
                let typed = match kind.as_str() {
                    "Equals string" => serde_json::Value::String(value.clone()),
                    "Equals number" => serde_json::Value::Number(value.parse().map_err(|_| format!("Rule {}: enter a finite number", index + 1))?),
                    "Equals boolean" => serde_json::Value::Bool(value.parse().map_err(|_| format!("Rule {}: enter true or false", index + 1))?),
                    _ => serde_json::Value::Null,
                };
                rules.assertions.push(Assertion::Equals { pointer: pointer.clone(), value: typed });
            }
            "Number =" | "Number <" | "Number <=" | "Number >" | "Number >=" => {
                let comparison = match kind.as_str() { "Number <" => NumericComparison::Less, "Number <=" => NumericComparison::LessOrEqual,
                    "Number >" => NumericComparison::Greater, "Number >=" => NumericComparison::GreaterOrEqual, _ => NumericComparison::Equals };
                rules.assertions.push(Assertion::Number { pointer: pointer.clone(), check: NumericCheck::Compare {
                    comparison, value: value.parse().map_err(|_| format!("Rule {}: enter a finite number", index + 1))? } });
            }
            "Text equals" | "Text contains" | "Text starts with" | "Text ends with" => {
                let comparison = match kind.as_str() { "Text contains" => TextComparison::Contains, "Text starts with" => TextComparison::StartsWith,
                    "Text ends with" => TextComparison::EndsWith, _ => TextComparison::Equals };
                rules.assertions.push(Assertion::Text { pointer: (!pointer.is_empty()).then(|| pointer.clone()), comparison, value: value.clone() });
            }
            "Variable string" | "Variable number" | "Variable boolean" => {
                let value_type = match kind.as_str() { "Variable number" => ScalarType::Number, "Variable boolean" => ScalarType::Boolean, _ => ScalarType::String };
                rules.assertions.push(Assertion::EqualsVariable { pointer: pointer.clone(), variable: value.clone(), value_type });
            }
            "Extract" => rules.extractors.push(Extractor {
                pointer: pointer.clone(),
                variable: value.clone(),
            }),
            "Number" => rules.assertions.push(Assertion::Number {
                pointer: pointer.clone(),
                check: serde_json::from_str(value).map_err(|_| format!("Rule {}: use a compare, range or approx numeric check", index + 1))?,
            }),
            "Typed assertion" => rules.assertions.push(serde_json::from_str(value)
                .map_err(|_| format!("Rule {}: invalid typed assertion JSON", index + 1))?),
            _ => return Err("Unknown rule type".into()),
        }
    }
    rules.validate()?;
    Ok(rules)
}
