//! A short-lived native dialog; values never enter view state or saved profiles.
mod dataset;
use super::*;
use rustman_application::runner::{
    inputs::{NamedInput, RuntimeInputs},
    preflight::{InputRequirement, RequirementKind},
};
struct RuntimeInputEditor {
    write_review: Option<Box<rustman_application::domain::scenario::ScenarioProfile>>,
    approve_writes: bool,
    rows: Vec<(InputRequirement, Entity<InputState>)>,
    dataset: Entity<dataset::DatasetEditor>,
    _subscription: Subscription,
    error: Option<String>,
}
impl RuntimeInputEditor {
    fn new(
        requirements: Vec<InputRequirement>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut names = HashSet::new();
        let rows: Vec<_> = requirements
            .into_iter()
            .filter(|r| names.insert((format!("{:?}", r.kind), r.binding.clone())))
            .map(|r| {
                let state = cx.new(|cx| {
                    InputState::new(window, cx)
                        .masked(true)
                        .localized_placeholder("Run-local value", window, cx)
                });
                (r, state)
            })
            .collect();
        let allowed = rows.iter().filter(|(r, _)| r.kind == RequirementKind::Variable)
            .filter_map(|(r, _)| r.binding.clone()).collect();
        let dataset = cx.new(|cx| dataset::DatasetEditor::new(allowed, window, cx));
        let subscription = cx.observe(&dataset, |_, _, cx| cx.notify());
        Self {
            write_review:None, approve_writes:false,
            rows,
            dataset,
            _subscription: subscription,
            error: None,
        }
    }
    fn take(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<RuntimeInputs> {
        if self.write_review.is_some() && !self.approve_writes {self.error=Some("Explicitly approve the listed writes or cancel; no traffic has started".into());cx.notify();return None;}
        let mut inputs =
            match self.dataset.read(cx).current(cx) {
                Ok(inputs) => inputs,
                Err(error) => {
                    self.error = Some(error);
                    cx.notify();
                    return None;
                }
            };
        if self.write_review.is_some() && !inputs.dataset.is_empty(){self.error=Some("Datasets cannot repeat industrial writes".into());cx.notify();return None;}
        for (need, input) in &self.rows {
            let value = input.read(cx).value().to_string();
            if value.is_empty() {
                let supplied_by_rows = need.kind == RequirementKind::Variable
                    && !inputs.dataset.is_empty()
                    && inputs.dataset.iter().all(|row| {
                        row.variables
                            .iter()
                            .any(|v| Some(v.name.as_str()) == need.binding.as_deref())
                    });
                if need.required && !supplied_by_rows {
                    self.error = Some(format!(
                        "{}: enter a value",
                        need.binding.as_deref().unwrap_or("Input")
                    ));
                    cx.notify();
                    return None;
                }
                continue;
            }
            let entry = NamedInput {
                name: need.binding.clone().unwrap_or_default(),
                value,
            };
            if need.kind == RequirementKind::ApiKey {
                inputs.api_keys.push(entry);
            } else {
                inputs.variables.push(entry);
            }
        }
        if let Err(error) = inputs.validate() {
            self.error = Some(error);
            cx.notify();
            return None;
        }
        for (_, input) in &self.rows {
            input.update(cx, |input, cx| input.set_value("", window, cx));
        }
        self.dataset
            .update(cx, |input, cx| input.clear(window, cx));
        Some(inputs)
    }
}
impl Render for RuntimeInputEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let layout = ui_layout::DialogLayout::new(window.viewport_size(), px(640.));
        v_flex()
            .size_full()
            .min_h_0()
            .gap_2()
            .child(Label::new("Run-local values and CSV cells are not saved with profiles or reports. Masking is display-only. Cancel discards these entries; existing session credentials are unchanged.").text_sm().whitespace_normal())
            .when_some(self.write_review.as_ref(),|view,profile| {
                let lines=profile.steps.iter().filter_map(|step| {
                    if let (rustman_application::domain::scenario::ScenarioSource::ModbusRead(input),rustman_application::domain::scenario::StepAction::ModbusWriteReadback{value})=(&step.source,&step.action){Some(format!("{}: {}:{} / unit {} / {} / {} raw values: {}",step.name,input.host,input.port,input.point.unit,input.point.target,input.point.count,value))}else{None}
                }).collect::<Vec<_>>().join("\n");
                view.child(div().max_h(px(150.)).overflow_y_scrollbar().child(Label::new(lines).text_sm().whitespace_normal()))
                    .child(Label::new("One execution only. Acknowledged writes can affect external equipment. Readback checks stored values, not physical actuation. Stop/error never retries or rolls back.").text_sm().whitespace_normal())
                    .child(Checkbox::new("scenario-approve-writes").label(tr("I approve these exact writes for this run only")).checked(self.approve_writes).on_click(cx.listener(|this,checked,_,cx|{this.approve_writes = *checked;cx.notify();})))
            })
            .when_some(self.error.clone(), |v, e| {
                v.child(
                    Label::new(e)
                        .text_color(cx.theme().danger)
                        .whitespace_normal(),
                )
            })
            .child(
                div().flex_1().min_h_0().overflow_y_scrollbar().child(
                    layout.content()
                        .gap_3()
                        .children(self.rows.iter().map(|(r, input)| {
                            v_flex()
                                .w_full()
                                .flex_shrink_0()
                                .gap_1()
                                .child(Label::new(format!(
                                    "{} / {}",
                                    r.binding.as_deref().unwrap_or("Input"),
                                    if r.kind == RequirementKind::ApiKey {
                                        "API key"
                                    } else {
                                        "Variable"
                                    }
                                )))
                                .child(
                                    Label::new(format!(
                                        "Step {} / {}{}",
                                        r.step,
                                        r.field,
                                        if r.required {
                                            ""
                                        } else if r.kind == RequirementKind::ApiKey {
                                            " (optional: available in session)"
                                        } else {
                                            " (optional: script-dependent)"
                                        }
                                    ))
                                    .text_xs(),
                                )
                                .child(Input::new(input).w_full().mask_toggle())
                        }))
                        .child(self.dataset.clone()),
                ),
            )
    }
}
impl RustmanAppView {
    pub(super) fn prompt_scenario_inputs(&mut self, requirements:Vec<InputRequirement>, id:RunProfileId, write_review:Option<Box<rustman_application::domain::scenario::ScenarioProfile>>, cx:&mut Context<Self>) {
        let view = cx.entity();
        let handle = self.window_handle;
        cx.defer(move |cx| { let _ = cx.update_window(handle, move |_, window, cx| {
            let editor = cx.new(|cx| {let mut editor=RuntimeInputEditor::new(requirements, window, cx);editor.write_review=write_review;editor});
            view.update(cx, |this, cx| {
                let view = cx.entity();
                this.open_deferred_confirmation(cx, move |dialog, window, _| {
                    let input = editor.clone(); let view = view.clone();
                    let layout = ui_layout::DialogLayout::new(window.viewport_size(), px(640.));
                    layout.frame(dialog).title(tr("Scenario runtime inputs"))
                        .child(Label::new(tr("Run-local only. Cancel sends no requests.")).whitespace_normal())
                        .child(layout.pane(px(360.)).child(editor.clone()))
                        .confirm().on_ok(move |_, window, cx| {
                            let write_review=input.read(cx).write_review.clone();
                            let Some(inputs) = input.update(cx, |input, cx| input.take(window, cx)) else { return false; };
                            view.update(cx, |this,cx| this.queue_gui_intent(GuiIntent::StartScenario { id, inputs, prompt_inputs:false, write_review }, cx))
                        })
                });
            });
        }); });
    }
    pub(super) fn prompt_runner_inputs(
        &mut self,
        requirements: Vec<InputRequirement>,
        draft: RunProfile,
        cx: &mut Context<Self>,
    ) {
        let view = cx.entity();
        let window = self.window_handle;
        cx.defer(move |cx| {let _=cx.update_window(window,move |_,window,cx| {
            let editor=cx.new(|cx|RuntimeInputEditor::new(requirements,window,cx));
            view.update(cx,|this,cx| {
                let view=cx.entity();
                this.open_deferred_confirmation(cx,move |dialog,window,_| {
                    let editor=editor.clone();let input=editor.clone();let view=view.clone();let draft=draft.clone();
                    let layout=ui_layout::DialogLayout::new(window.viewport_size(),px(640.));
                    layout.frame(dialog).title(tr("Workflow runtime inputs"))
                        .child(Label::new("Used only for this run. Values are not saved or included in reports. Cancel sends no requests.").whitespace_normal())
                        .child(layout.pane(px(360.)).child(editor))
                        .confirm().on_ok(move |_,window,cx| {
                            let Some(inputs)=input.update(cx,|input,cx|input.take(window,cx)) else {return false;};
                            view.update(cx,|this,cx|this.queue_gui_intent(GuiIntent::StartRunner{prompt_inputs:false,fixtures:draft.fixtures.clone(),inputs,rules:draft.rules.clone(),collection_id:draft.collection.to_string(),request_ids:draft.request_ids.iter().map(ToString::to_string).collect(),environment_id:draft.environment.map(|id|id.to_string()),options:draft.options.clone()},cx))
                        })
                });
            });
        });});
    }
}
