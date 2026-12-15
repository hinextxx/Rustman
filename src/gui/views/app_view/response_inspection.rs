use super::*;
use gpui_kit::component::{
    input::{Input, InputEvent},
    label::Label,
    Disableable,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ResponseTarget {
    Rest,
    Graphql,
}

impl ResponseTarget {
    fn state(self, view: &RustmanAppView) -> &ResponseInspection {
        match self {
            Self::Rest => &view.rest.response_inspection,
            Self::Graphql => &view.graphql.response_inspection,
        }
    }

    fn state_mut(self, view: &mut RustmanAppView) -> &mut ResponseInspection {
        match self {
            Self::Rest => &mut view.rest.response_inspection,
            Self::Graphql => &mut view.graphql.response_inspection,
        }
    }

    pub(super) fn response(self, view: &RustmanAppView) -> &ViewResponse {
        match self {
            Self::Rest => &view.view.response,
            Self::Graphql => &view.graphql.response,
        }
    }

    pub(super) fn complete_text(self, view: &RustmanAppView) -> bool {
        let response = self.response(view);
        response.retention_notice.is_none() && response.image.is_none()
            && !(self == Self::Rest && view.rest.binary_response.is_some())
    }

    fn identity(self, view: &RustmanAppView) -> (u64, String) {
        match self {
            Self::Rest => (
                view.rest.response_revision,
                view.rest.active_request_id.clone(),
            ),
            Self::Graphql => (
                view.graphql.response_revision,
                format!("graphql-{}", view.graphql.active_draft_index),
            ),
        }
    }
}

const MAX_MATCHES: usize = 1000;
const MAX_QUERY_BYTES: usize = 1024;
const CONTEXT_BYTES: usize = 160;

#[derive(Debug)]
struct MatchContext {
    before: SharedString,
    matched: SharedString,
    after: SharedString,
    line: usize,
    offset: usize,
}

#[derive(Default, Debug)]
struct SearchResults {
    matches: Vec<MatchContext>,
    capped: bool,
}

fn find_matches(lines: &[String], query: &str) -> SearchResults {
    if query.is_empty() || query.len() > MAX_QUERY_BYTES {
        return SearchResults::default();
    }
    let source = lines.join("\n");
    let mut results = SearchResults::default();
    let mut line = 1;
    let mut previous = 0;
    // Literal UTF-8 search uses the standard library. Bound retained contexts,
    // not the searched source; matches beyond the visual preview remain visible.
    for (start, matched) in source.match_indices(query).take(MAX_MATCHES + 1) {
        if results.matches.len() == MAX_MATCHES {
            results.capped = true;
            break;
        }
        line += source[previous..start]
            .bytes()
            .filter(|byte| *byte == b'\n')
            .count();
        previous = start;
        let end = start + matched.len();
        let mut left = start.saturating_sub(CONTEXT_BYTES);
        let mut right = (end + CONTEXT_BYTES).min(source.len());
        while !source.is_char_boundary(left) {
            left += 1;
        }
        while !source.is_char_boundary(right) {
            right -= 1;
        }
        results.matches.push(MatchContext {
            before: source[left..start].to_string().into(),
            matched: matched.to_string().into(),
            after: source[end..right].to_string().into(),
            line,
            offset: start,
        });
    }
    results
}

fn next_match(current: usize, count: usize, backwards: bool) -> usize {
    if count == 0 {
        0
    } else if backwards {
        (current + count - 1) % count
    } else {
        (current + 1) % count
    }
}

fn accepts_result(current: (u64, u64, &str), incoming: (u64, u64, &str)) -> bool {
    current == incoming
}

pub(in crate::gui::views::app_view) struct ResponseInspection {
    _subscriptions: Vec<Subscription>,
    search_input: Entity<InputState>,
    filter_input: Entity<InputState>,
    pub(in crate::gui::views::app_view) filter: String,
    query: String,
    generation: u64,
    revision: u64,
    request_id: String,
    task: Option<Task<()>>,
    results: Option<SearchResults>,
    active: usize,
}

impl ResponseInspection {
    pub(in crate::gui::views::app_view) fn new(
        target: ResponseTarget,
        window: &mut Window,
        cx: &mut Context<RustmanAppView>,
    ) -> Self {
        let search_input = cx.new(|cx| {
            InputState::new(window, cx)
                .localized_placeholder("Find in body (case-sensitive)", window, cx)
                .validate(|value, _| value.len() <= MAX_QUERY_BYTES)
        });
        let filter_input = cx.new(|cx| {
            InputState::new(window, cx)
                .localized_placeholder("Filter name or value", window, cx)
                .validate(|value, _| value.len() <= MAX_QUERY_BYTES)
        });
        let search_subscription = cx.subscribe(
            &search_input,
            move |view, input, event: &InputEvent, cx| match event {
                InputEvent::Change => {
                    target.state_mut(view).query = input.read(cx).value().to_string();
                    view.search_response(target, cx);
                }
                InputEvent::PressEnter { secondary: false, shift: false } => {
                    view.move_response_match(target, false, cx)
                }
                _ => {}
            },
        );
        let filter_subscription =
            cx.subscribe(&filter_input, move |view, input, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    target.state_mut(view).filter = input.read(cx).value().to_string();
                    match target {
                        ResponseTarget::Rest => view.sync_rest_tables(cx),
                        ResponseTarget::Graphql => view.sync_graphql_response_headers(cx),
                    }
                    cx.notify();
                }
            });
        Self {
            _subscriptions: vec![search_subscription, filter_subscription],
            search_input,
            filter_input,
            filter: String::new(),
            query: String::new(),
            generation: 0,
            revision: 0,
            request_id: String::new(),
            task: None,
            results: None,
            active: 0,
        }
    }
}

impl RustmanAppView {
    pub(in crate::gui::views::app_view) fn sync_response_inspection(
        &mut self,
        target: ResponseTarget,
        cx: &mut Context<Self>,
    ) {
        let (revision, request_id) = target.identity(self);
        let state = target.state_mut(self);
        if state.revision != revision || state.request_id != request_id {
            state.revision = revision;
            state.request_id = request_id;
            self.search_response(target, cx);
        }
    }

    fn search_response(&mut self, target: ResponseTarget, cx: &mut Context<Self>) {
        let state = target.state_mut(self);
        state.generation = state.generation.wrapping_add(1);
        state.task = None;
        state.results = None;
        state.active = 0;
        if state.query.is_empty() {
            cx.notify();
            return;
        }
        let generation = state.generation;
        let revision = state.revision;
        let request_id = state.request_id.clone();
        let query = state.query.clone();
        state.task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(150)).await;
            let Ok(Some(lines)) = this.update(cx, |view, _| {
                let state = target.state(view);
                accepts_result(
                    (state.generation, state.revision, &state.request_id),
                    (generation, revision, &request_id),
                )
                .then(|| target.response(view).raw_lines.clone())
            }) else {
                return;
            };
            let results = cx
                .background_executor()
                .spawn(async move { find_matches(&lines, &query) })
                .await;
            let _ = this.update(cx, |view, cx| {
                let state = target.state_mut(view);
                if accepts_result(
                    (state.generation, state.revision, &state.request_id),
                    (generation, revision, &request_id),
                ) {
                    state.results = Some(results);
                    cx.notify();
                }
            });
        }));
        cx.notify();
    }

    fn move_response_match(
        &mut self,
        target: ResponseTarget,
        backwards: bool,
        cx: &mut Context<Self>,
    ) {
        let state = target.state_mut(self);
        let count = state
            .results
            .as_ref()
            .map_or(0, |results| results.matches.len());
        state.active = next_match(state.active, count, backwards);
        cx.notify();
    }

    pub(super) fn render_response_search_bar(
        &self,
        target: ResponseTarget,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let state = target.state(self);
        let count = state
            .results
            .as_ref()
            .map_or(0, |results| results.matches.len());
        let label = if state.query.is_empty() {
            String::new()
        } else if let Some(results) = &state.results {
            format!(
                "{} / {}{}",
                if count == 0 { 0 } else { state.active + 1 },
                count,
                if results.capped { "+" } else { "" }
            )
        } else {
            "Searching...".into()
        };
        h_flex()
            .flex_shrink_0()
            .min_w_0()
            .gap_1()
            .px_3()
            .py_1()
            .flex_wrap()
            .child(
                div().flex_1().min_w_0().child(
                    Input::new(&state.search_input)
                        .small()
                        .prefix(IconName::Search)
                        .cleanable(true)
                        .w_full(),
                ),
            )
            .child(Label::new(label).text_xs())
            .when(target == ResponseTarget::Rest && self.rest.binary_response.is_some(), |bar| bar.child(
                Button::new("http-binary-inspection").small().label(tr("Inspect bytes"))
                    .on_click(cx.listener(|view, _, _, cx| view.open_binary_response(cx)))))
            .child(Button::new("response-comparison").small().ghost().label(tr("Compare"))
                .disabled(!target.complete_text(self))
                .tooltip("Complete text responses only; binary previews cannot be compared")
                .on_click(cx.listener(move |view,_,window,cx| view.open_response_comparison(target,window,cx))))
            .child(Button::new("response-json-navigation").small().ghost().label(tr("JSON tree"))
                .disabled(!target.complete_text(self))
                .tooltip("Inspect a frozen JSON value using JSON Pointer; complete text only")
                .on_click(cx.listener(move |view, _, window, cx| view.open_json_navigation(target, window, cx))))
            .when(target == ResponseTarget::Rest, |bar| bar.child(
                Button::new("http-execution-details").small().ghost().label(tr("Execution"))
                    .tooltip("Inspect frozen, redacted metadata from the last prepared HTTP attempt")
                    .on_click(cx.listener(|view, _, _, cx| view.open_http_execution_details(cx)))))
            .child(
                Button::new("response-search-previous")
                    .small()
                    .ghost()
                    .icon(IconName::ChevronUp)
                    .tooltip(tr("Previous match"))
                    .disabled(count == 0)
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.move_response_match(target, true, cx)
                    })),
            )
            .child(
                Button::new("response-search-next")
                    .small()
                    .ghost()
                    .icon(IconName::ChevronDown)
                    .tooltip(tr("Next match (Enter)"))
                    .disabled(count == 0)
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.move_response_match(target, false, cx)
                    })),
            )
    }

    pub(super) fn response_search_active(&self, target: ResponseTarget) -> bool {
        !target.state(self).query.is_empty()
    }

    pub(super) fn render_response_match(
        &self,
        target: ResponseTarget,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let state = target.state(self);
        if state.query.is_empty() {
            return None;
        }
        let content = if let Some(results) = &state.results {
            if let Some(found) = results.matches.get(state.active) {
                v_flex()
                    .gap_2()
                    .w_full()
                    .min_w_0()
                    .child(
                        Label::new(format!(
                            "Raw body match - line {}, byte {}{}",
                            found.line,
                            found.offset,
                            if results.capped {
                                " (first 1000 matches)"
                            } else {
                                ""
                            }
                        ))
                        .text_xs(),
                    )
                    .child(
                        Label::new(found.matched.clone())
                            .w_full()
                            .whitespace_normal()
                            .text_sm()
                            .font_weight(FontWeight::BOLD)
                            .text_color(cx.theme().primary),
                    )
                    .child(
                        Label::new(format!(
                            "Before: {}",
                            found.before.replace(['\r', '\n'], " ")
                        ))
                        .w_full()
                        .whitespace_normal()
                        .text_xs(),
                    )
                    .child(
                        Label::new(format!("After: {}", found.after.replace(['\r', '\n'], " ")))
                            .w_full()
                            .whitespace_normal()
                            .text_xs(),
                    )
                    .child(
                        Label::new(
                            "Match context only. Clear search to return to the response preview.",
                        )
                        .text_xs()
                        .whitespace_normal(),
                    )
                    .into_any_element()
            } else {
                return Some(
                    self.render_empty_state(
                        cx,
                        "No matches",
                        "Search uses literal, case-sensitive text in the retained raw body.",
                    )
                    .into_any_element(),
                );
            }
        } else {
            return Some(
                self.render_empty_state(
                    cx,
                    "Searching response",
                    "The response is unchanged; matching runs in the background.",
                )
                .into_any_element(),
            );
        };
        Some(
            fill_scroll_viewport(
                ElementId::Name(
                    format!("response-match-{}-{}", state.generation, state.active).into(),
                ),
                div().p_3().child(content),
            )
            .into_any_element(),
        )
    }

    pub(super) fn render_response_filter(
        &self,
        target: ResponseTarget,
        cookies: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let table = match target {
            ResponseTarget::Rest if cookies => &self.rest.response_cookies_table,
            ResponseTarget::Rest => &self.rest.response_headers_table,
            ResponseTarget::Graphql => &self.graphql.response_headers_table,
        };
        let (visible, total) = table.read(cx).delegate().filter_counts();
        h_flex()
            .flex_shrink_0()
            .min_w_0()
            .gap_2()
            .px_3()
            .py_1()
            .child(
                div().flex_1().min_w_0().child(
                    Input::new(&target.state(self).filter_input)
                        .small()
                        .prefix(IconName::Search)
                        .cleanable(true)
                        .w_full(),
                ),
            )
            .child(Label::new(format!("{visible} / {total}")).text_xs())
    }
}
