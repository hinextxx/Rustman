use super::*;
use rustman_application::runner::scenario::ScenarioReport;

impl RustmanAppView {
    pub(super) fn show_scenario_review(&mut self, review: rustman_application::runner::scenario::review::ScenarioReview, cx: &mut Context<Self>) {
        self.open_deferred_dialog(cx, move |dialog, window, cx| {
            let layout = ui_layout::DialogLayout::new(window.viewport_size(), px(780.));
            layout.frame(dialog).title(tr("Scenario static review"))
                .child(Label::new(format!("{} / {}", review.name, review.id)).text_sm().whitespace_normal())
                .child(Label::new(format!("{} ordered steps x {} iterations = {} operations / {} ms per step", review.steps.len(), review.iterations, review.total, review.timeout_ms)).text_sm().whitespace_normal())
                .child(layout.pane(px(420.)).overflow_y_scrollbar().child(v_flex().w_full().gap_2()
                    .children(review.notices.iter().map(|notice| Label::new(notice.clone()).text_xs().whitespace_normal()))
                    .child(Label::new(format!("{} unresolved required inputs; scripts and extracted values are not evaluated here", review.missing.len())).text_sm().whitespace_normal())
                    .children(review.requirements.iter().map(|need| Label::new(format!("{}{}", need.description(), if review.missing.contains(need) { " / missing" } else { " / checked at Run" })).text_xs().whitespace_normal()))
                    .children(review.steps.iter().enumerate().map(|(i, step)| {
                        v_flex().w_full().gap_1().py_2().border_t_1().border_color(cx.theme().border)
                            .child(Label::new(format!("{}. {} / {}{}", i + 1, step.name, step.action.label(), if step.mutating { " / may change remote state" } else { "" })).text_sm().whitespace_normal())
                            .child(Label::new(format!("{} / {}", step.id, step.budget)).text_xs().whitespace_normal())
                            .children(step.bindings.iter().map(|binding| Label::new(binding.clone()).text_xs().whitespace_normal()))
                            .when(!step.extracted.is_empty(), |v| v.child(Label::new(format!("Produced after success: {}", step.extracted.join(", "))).text_xs().whitespace_normal()))
                    }))
                ))
                .child(Label::new("Not execution approval. Save explicitly; Run saved recaptures current definitions and revalidates inputs. No values or payloads are included here; authored names are visible.").text_xs().whitespace_normal())
        });
    }
    pub(super) fn show_scenario_reports(&mut self, reports: Vec<ScenarioReport>, cx: &mut Context<Self>) {
        if reports.is_empty() { self.set_local_toast_message("No recent scenario summaries",cx); return; }
        let view = cx.entity();
        self.open_deferred_dialog(cx, move |dialog,window,cx| {
            let layout=ui_layout::DialogLayout::new(window.viewport_size(),px(720.));
            layout.frame(dialog).title(tr("Recent scenario runs"))
                .child(Label::new("Up to 10 summaries / 2 MiB. No inputs, event bodies or execution permission. User-defined names may contain sensitive text.").text_sm().whitespace_normal())
                .child(layout.pane(px(360.)).overflow_y_scrollbar().children(reports.iter().enumerate().map(|(i,report)| {
                    let view=view.clone();let id=report.report.id;
                    ui_layout::navigation_list_item(("recent-scenario",i),cx.theme()).w_full().px_2().py_2()
                        .child(v_flex().min_w_0().child(Label::new(report.report.name.clone()).truncate())
                            .child(Label::new(format!("{:?} / {} / {} steps",report.report.status,id,report.report.results.len())).text_xs().whitespace_normal()))
                        .on_click(move|_,window,cx|{window.close_dialog(cx);view.update(cx,|this,cx|{this.queue_gui_intent(GuiIntent::LoadScenarioResult{id},cx);});})
                })))
        });
    }
    pub(super) fn show_runner_details(&mut self, cx: &mut Context<Self>) {
        let Some(r)=&self.runner else{return;};
        let detail=r.detail.chars().take(16000).collect::<String>();
        let title=format!("{} result details",r.displayed_kind.label());
        self.open_deferred_dialog(cx,move|dialog,window,_| {
            let layout=ui_layout::DialogLayout::new(window.viewport_size(),px(780.));
            layout.frame(dialog).title(title.clone())
                .child(layout.pane(px(360.)).overflow_y_scrollbar().child(Label::new(detail.clone()).text_sm().whitespace_normal()))
        });
    }
}
