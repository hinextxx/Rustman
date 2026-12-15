use super::*;
use gpui_kit::component::{WindowExt, label::Label, dialog::DialogButtonProps, input::{Textarea, TextareaState}, select::Select};

impl RustmanAppView {
    pub(super) fn open_definition_paste(
        &self,
        title: &'static str,
        instructions: &'static str,
        placeholder: &'static str,
        review: impl Fn(&mut Self, &str, u8, &mut Context<Self>) -> Result<(), String> + 'static,
        cx: &mut Context<Self>,
    ) {
        let parent = cx.entity();
        let review = std::rc::Rc::new(review);
        self.defer_dialog_open(None, cx, move |window, cx| {
            let input = cx.new(|cx| TextareaState::new(window, cx).rows(7).placeholder(placeholder));
            let format = cx.new(|cx| SelectState::new(vec!["Spreadsheet TSV", "CSV"], Some(IndexPath::default().row(0)), window, cx));
            let error = cx.new(|_| String::new());
            let focus = input.read(cx).focus_handle(cx);
            window.open_alert_dialog(cx, move |dialog, window, cx| {
                let layout = ui_layout::DialogLayout::new(window.viewport_size(), px(680.));
                let input = input.clone(); let format = format.clone(); let error = error.clone();
                let parent = parent.clone(); let review = review.clone();
                let message = error.read(cx).clone();
                layout.frame(dialog).title(title)
                    .child(layout.scrolling_form(px(340.)).gap_2()
                        .child(Label::new(instructions).whitespace_normal())
                        .child(div().w_full().h(px(32.)).flex_shrink_0().child(Select::new(&format).w_full()))
                        .child(div().w_full().h(px(170.)).flex_shrink_0().child(Textarea::new(&input).h(px(170.)).w_full()))
                        .when(!message.is_empty(), |form| form.child(Label::new(message).whitespace_normal().text_color(cx.theme().danger))))
                    .confirm().button_props(DialogButtonProps::default().show_cancel(true).ok_text(tr("Review rows")))
                    .on_ok(move |_, window, cx| {
                        let delimiter = if format.read(cx).selected_value() == Some(&"CSV") { b',' } else { b'\t' };
                        let text = input.read(cx).value().to_string();
                        let result = parent.update(cx, |this, cx| review(this, &text, delimiter, cx));
                        match result {
                            Ok(()) => true,
                            Err(message) => { error.update(cx, |error, cx| { *error = message; cx.notify(); }); window.refresh(); false }
                        }
                    })
            });
            focus.focus(window, cx);
        });
    }
}
