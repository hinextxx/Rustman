//! Bounded inline editing with explicit submission and no focus-loss effects.
use super::*;
use gpui_kit::component::{
    input::{Input, InputEvent},
    select::Select,
    popover::Popover,
    label::Label,
};

type Commit = Box<dyn Fn(&str, &mut Window, &mut App) -> Result<(), String>>;
type Cancel = Box<dyn Fn(&mut Window, &mut App)>;

pub(super) struct PointCellEditor {
    input: Entity<InputState>,
    choice: Option<Entity<SelectState<Vec<String>>>>,
    commit: Commit,
    cancel: Cancel,
    error: Option<String>,
    error_open: bool,
    action: &'static str,
}

impl PointCellEditor {
    pub(super) fn new(
        value: String,
        mut choices: Vec<String>,
        action: &'static str,
        commit: impl Fn(&str, &mut Window, &mut App) -> Result<(), String> + 'static,
        cancel: impl Fn(&mut Window, &mut App) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).default_value(value.clone()));
        cx.subscribe_in(&input, window, |this, _, event, window, cx| {
            if matches!(
                event,
                InputEvent::PressEnter {
                    secondary: false,
                    shift: false
                }
            ) {
                this.submit(window, cx);
            }
        })
        .detach();
        let choice = if choices.is_empty() {
            None
        } else {
            // Preserve accepted aliases from existing definitions without silently changing type.
            if !choices.contains(&value) {
                choices.insert(0, value.clone());
            }
            let selected = choices
                .iter()
                .position(|item| item == &value)
                .map(|i| IndexPath::default().row(i));
            Some(cx.new(|cx| SelectState::new(choices, selected, window, cx)))
        };
        if let Some(choice) = &choice {
            choice.update(cx, |choice, cx| choice.focus(window, cx));
        } else {
            input.update(cx, |input, cx| {
                input.focus(window, cx);
                input.select_all(window, cx);
            });
        }
        Self {
            input,
            choice,
            commit: Box::new(commit),
            cancel: Box::new(cancel),
            error: None,
            error_open: false,
            action,
        }
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let value = self.choice.as_ref().map_or_else(
            || self.input.read(cx).value().to_string(),
            |choice| {
                choice
                    .read(cx)
                    .selected_value()
                    .cloned()
                    .unwrap_or_default()
            },
        );
        self.error = (self.commit)(&value, window, cx).err();
        self.error_open = self.error.is_some();
        cx.notify();
    }
}

impl Render for PointCellEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        h_flex()
            .id("point-cell-editor")
            .key_context("RustmanPointCell")
            .tab_group()
            .w_full()
            .min_w_0()
            .gap_1()
            .items_center()
            .on_action(|_: &crate::gui::actions::NextCellControl, window, cx| window.focus_next(cx))
            .on_action(|_: &crate::gui::actions::PreviousCellControl, window, cx| window.focus_prev(cx))
            // Kit resolves Escape to an action before dispatching raw key events.
            .capture_action(cx.listener(|this, _: &gpui_kit::component::input::Escape, window, cx| {
                cx.stop_propagation();
                (this.cancel)(window, cx);
            }))
            .capture_action(cx.listener(|this, _: &gpui_kit::base::actions::Cancel, window, cx| {
                cx.stop_propagation();
                (this.cancel)(window, cx);
            }))
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    cx.stop_propagation();
                    (this.cancel)(window, cx);
                }
            }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(if let Some(choice) = &self.choice {
                        Select::new(choice).xsmall().w_full().into_any_element()
                    } else {
                        Input::new(&self.input).xsmall().w_full().into_any_element()
                    }),
            )
            .when_some(self.error.clone(), |row, error| row.child(Popover::new("cell-validation")
                .anchor(Anchor::TopRight)
                .open(self.error_open)
                .on_open_change(cx.listener(|this, open, _, cx| {
                    this.error_open = *open && this.error.is_some(); cx.notify();
                }))
                .trigger(Button::new("cell-error")
                    .xsmall().ghost().icon(IconName::Info)
                    .text_color(cx.theme().danger)
                    .accessibility_label(tr("Cell validation details"))
                    .tooltip(tr("Validation details"))
                    .tab_stop(true))
                .child(Label::new(error).whitespace_normal().text_color(cx.theme().danger))
                .w(px(300.))))
            .child(Button::new("cell-commit")
                    .xsmall()
                    .ghost()
                    .icon(IconName::Check)
                    .accessibility_label(self.action)
                    .tooltip(self.error.clone().unwrap_or_else(|| self.action.into()))
                    .when(self.error.is_some(), |button| {
                        button.text_color(cx.theme().danger)
                    })
                    .on_click(cx.listener(|this, _, window, cx| this.submit(window, cx))),
            )
            .child(
                Button::new("cell-cancel")
                    .xsmall()
                    .ghost()
                    .icon(IconName::Close)
                    .accessibility_label(tr("Cancel cell edit"))
                    .tooltip(tr("Cancel cell edit (Escape)"))
                    .on_click(cx.listener(|this, _, window, cx| (this.cancel)(window, cx))),
            )
    }
}
