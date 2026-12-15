//! Typed authoring over existing scenario DTOs; advanced JSON preserves all fields.
use super::*;
use serde_json::Value;

pub(super) struct Changed;
enum Control {
    Text(Entity<InputState>),
    Choice(Entity<SelectState<Vec<String>>>),
    Lines(Entity<EditorState>),
}
struct Field {
    path: &'static str,
    label: &'static str,
    numeric: bool,
    control: Control,
}
pub(super) struct IndustrialForm {
    source: ScenarioSource,
    fields: Vec<Field>,
    json: Entity<EditorState>,
    advanced: bool,
    error: Option<String>,
    subscriptions: Vec<Subscription>,
}
impl EventEmitter<Changed> for IndustrialForm {}

impl IndustrialForm {
    pub(super) fn new(source: ScenarioSource, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let json = cx.new(|cx| EditorState::new(window, cx).language("json"));
        let mut form = Self {
            source,
            fields: vec![],
            json,
            advanced: false,
            error: None,
            subscriptions: vec![],
        };
        form.rebuild(window, cx);
        form
    }
    fn value(&self) -> Value {
        match &self.source {
            ScenarioSource::ModbusRead(v) => serde_json::to_value(v),
            ScenarioSource::OpcUa(v) => serde_json::to_value(v),
            ScenarioSource::PlcRead(v) => serde_json::to_value(v),
            _ => unreachable!("industrial form only"),
        }
        .expect("serializable scenario definition")
    }
    pub(super) fn current(&self, cx: &App) -> Result<ScenarioSource, String> {
        let value = if self.advanced {
            let text = self.json.read(cx).value();
            if text.len() > 16384 {
                return Err("Industrial configuration exceeds 16 KiB".into());
            }
            serde_json::from_str(&text).map_err(|_| "Invalid industrial JSON")?
        } else {
            let mut value = self.value();
            for field in &self.fields {
                let text = match &field.control {
                    Control::Text(input) => input.read(cx).value().to_string(),
                    Control::Choice(input) => input
                        .read(cx)
                        .selected_value()
                        .cloned()
                        .ok_or_else(|| format!("Choose {}", field.label))?,
                    Control::Lines(input) => input.read(cx).value().to_string(),
                };
                let target = value.pointer_mut(field.path).expect("owned field schema");
                *target = if field.numeric {
                    Value::from(
                        text.trim()
                            .parse::<u64>()
                            .map_err(|_| format!("{} must be an unsigned integer", field.label))?,
                    )
                } else if target.is_boolean() {
                    Value::Bool(text == "true")
                } else if matches!(field.control, Control::Lines(_)) {
                    Value::Array(
                        text.lines()
                            .map(|s| Value::String(s.trim().into()))
                            .collect(),
                    )
                } else {
                    Value::String(text)
                };
            }
            value
        };
        let source = match self.source {
            ScenarioSource::ModbusRead(_) => ScenarioSource::ModbusRead(
                serde_json::from_value(value).map_err(|_| "Invalid Modbus field type or range")?,
            ),
            ScenarioSource::OpcUa(_) => ScenarioSource::OpcUa(
                serde_json::from_value(value).map_err(|_| "Invalid OPC UA field type or range")?,
            ),
            ScenarioSource::PlcRead(_) => ScenarioSource::PlcRead(
                serde_json::from_value(value).map_err(|_| "Invalid PLC field type or range")?,
            ),
            _ => unreachable!(),
        };
        match &source {
            ScenarioSource::ModbusRead(v) => v.validate(),
            ScenarioSource::OpcUa(v) => v.validate(),
            ScenarioSource::PlcRead(v) => v.validate(),
            _ => unreachable!(),
        }
        .map_err(str::to_string)?;
        Ok(source)
    }
    fn rebuild(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.subscriptions.clear();
        let value = self.value();
        self.json.update(cx, |state, cx| {
            state.set_value(serde_json::to_string_pretty(&value).unwrap(), window, cx)
        });
        self.subscriptions
            .push(cx.subscribe(&self.json, |_, _, _: &InputEvent, cx| {
                cx.emit(Changed);
                cx.notify();
            }));
        let mut specs = vec![
            ("/host", "Host"),
            ("/port", "Port"),
            ("/timeout_ms", "Timeout (ms)"),
        ];
        specs.extend(match self.source {
            ScenarioSource::ModbusRead(_) => vec![
                ("/transport", "Transport"),
                ("/serial/device", "Serial device"),
                ("/serial/baud_rate", "Baud rate"),
                ("/serial/parity", "Parity"),
                ("/serial/stop_bits", "Stop bits"),
                ("/serial/virtual_port", "Virtual PTY"),
                ("/point/target", "Address"),
                ("/point/unit", "Unit"),
                ("/point/count", "Count"),
                ("/point/data_type", "Data type"),
                ("/point/address_base", "Address base"),
                ("/point/word_order", "Word order"),
                ("/point/byte_swap", "Byte swap"),
                ("/point/scale", "Scale"),
                ("/point/offset", "Offset"),
            ],
            ScenarioSource::OpcUa(_) => vec![
                ("/endpoint_path", "Endpoint path"),
                ("/publishing_ms", "Publishing (ms)"),
                ("/security/mode", "Anonymous channel security"),
                ("/security/pki_dir", "Trusted PKI directory (path)"),
                ("/security/certificate_path", "Client certificate (path)"),
                ("/security/private_key_path", "Client private key (path)"),
                ("/nodes", "Node IDs (one per line)"),
            ],
            ScenarioSource::PlcRead(_) => vec![
                ("/protocol", "PLC protocol"),
                ("/target", "Address / tag"),
                ("/data_type", "Data type"),
                ("/word_order", "Word order"),
                ("/byte_swap", "Byte swap"),
            ],
            _ => unreachable!(),
        });
        self.fields = specs
            .into_iter()
            .map(|(path, label)| {
                let entry = value.pointer(path).expect("owned field schema");
                let text = entry
                    .as_str()
                    .map(str::to_string)
                    .unwrap_or_else(|| entry.to_string());
                let mut choices: Vec<String> = if entry.is_boolean() {
                    vec!["false", "true"]
                } else if path == "/transport" {
                    vec!["tcp", "rtu"]
                } else if path == "/serial/parity" {
                    vec!["None", "Even", "Odd"]
                } else if path == "/serial/stop_bits" {
                    vec!["1", "2"]
                } else if path == "/security/mode" {
                    vec!["none", "basic256_sha256_sign_and_encrypt"]
                } else if path == "/protocol" {
                    vec!["siemens_s7", "omron_fins", "mitsubishi_mc", "ethernet_ip"]
                } else if path.ends_with("/word_order") {
                    vec!["big", "little"]
                } else if path.ends_with("/address_base") {
                    vec!["0", "1"]
                } else if path.ends_with("/data_type") {
                    if matches!(self.source, ScenarioSource::PlcRead(_)) {
                        rustman_application::domain::request::industrial::PLC_POINT_TYPES.to_vec()
                    } else {
                        rustman_application::domain::request::industrial::MODBUS_POINT_TYPES.to_vec()
                    }
                } else {
                    vec![]
                }
                .into_iter()
                .map(str::to_string)
                .collect();
                let control = if !choices.is_empty() {
                    if !choices.contains(&text) {
                        choices.push(text.clone());
                    }
                    let index = choices.iter().position(|s| s == &text).unwrap();
                    let input = cx.new(|cx| {
                        SelectState::new(choices, Some(IndexPath::new(index)), window, cx)
                    });
                    self.subscriptions.push(cx.subscribe(
                        &input,
                        |_, _, _: &SelectEvent<Vec<String>>, cx| {
                            cx.emit(Changed);
                            cx.notify();
                        },
                    ));
                    Control::Choice(input)
                } else if entry.is_array() {
                    let input = cx.new(|cx| {
                        EditorState::new(window, cx).default_value(
                            entry
                                .as_array()
                                .unwrap()
                                .iter()
                                .map(|v| v.as_str().unwrap_or_default())
                                .collect::<Vec<_>>()
                                .join("\n"),
                        )
                    });
                    self.subscriptions
                        .push(cx.subscribe(&input, |_, _, _: &InputEvent, cx| {
                            cx.emit(Changed);
                            cx.notify();
                        }));
                    Control::Lines(input)
                } else {
                    let input = cx.new(|cx| InputState::new(window, cx).default_value(text));
                    self.subscriptions
                        .push(cx.subscribe(&input, |_, _, _: &InputEvent, cx| {
                            cx.emit(Changed);
                            cx.notify();
                        }));
                    Control::Text(input)
                };
                Field {
                    path,
                    label,
                    numeric: entry.is_number(),
                    control,
                }
            })
            .collect();
    }
    fn toggle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.current(cx) {
            Ok(source) => {
                self.source = source;
                self.advanced = !self.advanced;
                self.error = None;
                self.rebuild(window, cx);
                cx.emit(Changed);
            }
            Err(error) => self.error = Some(error),
        }
        cx.notify();
    }
}
impl Render for IndustrialForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rtu = self.fields.iter().find(|field| field.path == "/transport")
            .is_some_and(|field| matches!(&field.control, Control::Choice(input) if input.read(cx).selected_value().is_some_and(|v| v == "rtu")));
        v_flex().w_full().gap_2()
            .child(h_flex().justify_between().items_center()
                .child(Label::new(if self.advanced {"Advanced configuration"}else{"Connection and point"}).text_sm())
                .child(Button::new("scenario-industrial-form-toggle").small().label(if self.advanced {tr("Form")}else{"Advanced JSON"})
                    .on_click(cx.listener(|this,_,window,cx|this.toggle(window,cx)))))
            .when_some(self.error.clone(),|view,error|view.child(Label::new(error).text_color(cx.theme().danger).text_sm().whitespace_normal()))
            .when(self.advanced,|view|view.child(div().h(px(250.)).child(Editor::new(&self.json).size_full())))
            .when(!self.advanced,|view|view.child(h_flex().w_full().items_start().flex_wrap().gap_2().children(self.fields.iter().filter(|field| if field.path.starts_with("/serial/") {rtu} else { !(rtu && matches!(field.path,"/host"|"/port")) }).map(|field| {
                v_flex().w(if matches!(field.control,Control::Lines(_)) {px(420.)}else if field.path=="/host" {px(240.)}else{px(170.)}).min_w_0().gap_1()
                    .child(Label::new(field.label).text_xs())
                    .child(match &field.control {
                        Control::Text(input)=>Input::new(input).w_full().into_any_element(),
                        Control::Choice(input)=>Select::new(input).w_full().into_any_element(),
                        Control::Lines(input)=>div().h(px(100.)).child(Editor::new(input).size_full()).into_any_element(),
                    })
            }))))
            .when(matches!(self.source,ScenarioSource::OpcUa(_)),|view|view.child(Label::new("Anonymous identity only. Secure mode requires explicit mutual trust and existing identity files. Paths are saved, not file contents; portable export replaces paths with run-local bindings. No automatic trust or downgrade.").text_xs().whitespace_normal()))
            .when(matches!(self.source,ScenarioSource::PlcRead(_)),|view|view.child(Label::new("PLC routing options are preserved; use Advanced JSON to edit them. Changing the protocol requires compatible options.").text_xs().whitespace_normal()))
    }
}
