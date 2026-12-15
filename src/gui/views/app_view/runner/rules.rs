use super::*;
use rustman_application::domain::{
    runner_rules::{RequestRules, StepRules, MAX_RULE_CONFIG_BYTES},
    RequestId,
};
use rustman_application::runner::rules::RuleResult;

pub(super) fn rule_summary(rules: &[RuleResult]) -> String {
    if rules.is_empty() {
        return "No declarative rules evaluated".into();
    }
    rules
        .iter()
        .map(|r| format!("{:?} {}: {:?}", r.kind, r.index + 1, r.outcome))
        .collect::<Vec<_>>()
        .join("; ")
}
pub(super) fn parse_rules(value: &str) -> Result<StepRules, String> {
    if value.len() > MAX_RULE_CONFIG_BYTES {
        return Err("Rule configuration exceeds 64 KiB".into());
    }
    let rules: StepRules = serde_json::from_str(value).map_err(|e| {
        format!(
            "Invalid rule JSON at line {}, column {}",
            e.line(),
            e.column()
        )
    })?;
    rules.validate()?;
    Ok(rules)
}
impl RustmanAppView {
    pub(super) fn edit_runner_rules(
        &mut self,
        id: RequestId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(r) = self.runner.as_ref() else {
            return;
        };
        let rules = r
            .rules
            .iter()
            .find(|r| r.request_id == id)
            .map(|r| r.rules.clone())
            .unwrap_or_default();
        let Some(request) = r.catalog.requests.iter().find(|request| request.id == id) else { return; };
        let mqtt = request.protocol == rustman_application::runner::RunProtocol::Mqtt;
        let editor = cx.new(|cx| super::rule_editor::RuleEditor::new(request.protocol, rules, window, cx));
        let view = cx.entity();
        let collection = r.catalog.collection;
        self.open_deferred_confirmation(cx, move |dialog,window,_| {
            let view=view.clone(); let input=editor.clone();
            let layout=ui_layout::DialogLayout::new(window.viewport_size(),px(720.));
            layout.frame(dialog).title(tr("Request workflow rules"))
                .child(Label::new(if mqtt {
                    "Choose one MQTT scenario. Publish checks transmission/broker ACK, not subscriber delivery. Round Trip subscribes to the saved publish topic, then matches its exact bytes; JSON rules inspect the received message."
                } else { "Additional checks only; failed protocol/script outcomes stay failed. Save the profile to retain rules." }).whitespace_normal())
                .when(mqtt, |dialog| dialog.child(Label::new("Each step uses a generated client ID and clean session, not the interactive connection or saved subscription list. Last Will is unsupported. Saved Retain is respected. Save the profile to retain rules.").text_xs().whitespace_normal()))
                .child(layout.pane(px(340.)).child(editor.clone()))
                .child(Label::new("Expected assertion values are saved user content, not secret-scanned. Reports omit expected/actual values and extracted data.").text_xs().whitespace_normal())
                .confirm().on_ok(move |_,_,cx| {
                    let Some(rules)=input.update(cx,|editor,cx|editor.validated(cx)) else {return false;};
                    view.update(cx,|this,cx| {

                        let Some(r)=this.runner.as_mut().filter(|r|r.catalog.collection==collection && r.running.is_none()) else {return false;};
                        r.rules.retain(|r|r.request_id!=id);
                        if !rules.is_empty() {r.rules.push(RequestRules{request_id:id,rules});}
                        cx.notify();true
                    })
                })
        });
    }
}
