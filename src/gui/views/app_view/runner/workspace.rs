//! Runner presentation modes share one editor owner and one captured execution owner.
use super::*;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum RunnerPane {
    #[default]
    Collection,
    Scenario,
    Results,
}

impl RustmanAppView {
    pub(in crate::gui::views::app_view) fn has_unsaved_scenario(&self, cx: &App) -> bool {
        self.runner
            .as_ref()
            .and_then(|r| r.scenario_editor.as_ref())
            .is_some_and(|editor| editor.read(cx).has_unsaved_draft(cx))
    }

    pub(in crate::gui::views::app_view) fn save_runner_workspace(
        &mut self,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(r) = self
            .runner
            .as_ref()
            .filter(|r| r.active && self.active_module == AppModule::Rest)
        else {
            return false;
        };
        if r.running.is_some() {
            return true;
        }
        if r.pane == RunnerPane::Scenario {
            if let Some(editor) = r.scenario_editor.clone() {
                editor.update(cx, |editor, cx| editor.save(cx));
            }
        } else if r.pane == RunnerPane::Collection {
            self.save_runner_profile_draft(false, cx);
        }
        true
    }

    fn select_runner_pane(&mut self, index: usize, cx: &mut Context<Self>) {
        if index == 1 {
            self.queue_gui_intent(GuiIntent::LoadScenarios, cx);
        } else if let Some(r) = self.runner.as_mut() {
            r.pane = if index == 2 {
                RunnerPane::Results
            } else {
                RunnerPane::Collection
            };
        }
        self.restore_workspace_focus(cx);
        cx.notify();
    }

    pub(super) fn render_runner_navigation(&self, cx: &Context<Self>) -> impl IntoElement {
        let r = self
            .runner
            .as_ref()
            .expect("runner navigation has an owner");
        self.workspace_tabs(
            "runner-workspace-panes",
            match r.pane {
                RunnerPane::Collection => 0,
                RunnerPane::Scenario => 1,
                RunnerPane::Results => 2,
            },
        )
            .child(Tab::new().label(tr("Quick run")))
            .child(Tab::new().label(if self.has_unsaved_scenario(cx) {
                "Scenario *"
            } else {
                tr("Scenario")
            }))
            .child(Tab::new().label(tr("Results")))
            .on_click(cx.listener(|this, index: &usize, _, cx| this.select_runner_pane(*index, cx)))
    }

    pub(super) fn render_runner_results(&self, cx: &Context<Self>) -> impl IntoElement {
        let r = self.runner.as_ref().expect("runner results have an owner");
        v_flex()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .gap_2()
            .child(
                h_flex()
                    .items_center()
                    .flex_wrap()
                    .flex_shrink_0()
                    .gap_2()
                    .child(
                        Button::new("runner-result-details")
                            .small()
                            .label(tr("Details"))
                            .disabled(r.report.is_none())
                            .on_click(cx.listener(|this, _, _, cx| this.show_runner_details(cx))),
                    )
                    .children(
                        ["All", "Passed", "Failed", "Skipped"]
                            .into_iter()
                            .enumerate()
                            .map(|(index, label)| {
                                Button::new(("runner-filter", index))
                                    .small()
                                    .label(label)
                                    .selected(r.filter == index)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(r) = this.runner.as_mut() {
                                            r.filter = index;
                                        }
                                        this.refresh_runner_results(cx);
                                        cx.notify();
                                    }))
                            }),
                    )
                    .child(
                        Label::new(r.progress.as_ref().map_or_else(
                            || {
                                format!(
                                    "{} results{}",
                                    r.displayed_kind.label(),
                                    r.report
                                        .as_ref()
                                        .map(|report| format!(" / {} / {}", report.name, report.id))
                                        .unwrap_or_default()
                                )
                            },
                            |p| {
                                format!(
                                    "{} / {} / {}  {}",
                                    r.displayed_kind.label(),
                                    p.completed,
                                    p.total,
                                    runner_phase(p)
                                )
                            },
                        ))
                        .text_sm()
                        .flex_1()
                        .min_w(px(160.))
                        .truncate(),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .overflow_hidden()
                    .child(DataTable::new(&r.table)),
            )
            .child(
                v_flex()
                    .max_h(px(56.))
                    .flex_shrink_0()
                    .overflow_y_scrollbar()
                    .child(Label::new(r.detail.clone()).text_sm().whitespace_normal()),
            )
    }
}
