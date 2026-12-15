use super::*;
use gpui_kit::component::{input::{Editor, EditorState, Input}, label::Label, select::Select, Disableable};
use rustman_application::simulator::{HttpResponseConfig, HttpSequenceExhaustion, HttpSequenceStep, validate_http_sequence};

pub(in crate::gui::views::app_view) struct SequenceRow {
    status: Entity<InputState>, delay: Entity<InputState>, body: Entity<EditorState>,
}
pub(in crate::gui::views::app_view) struct SequenceEditor {
    rows: Vec<SequenceRow>, exhaustion: Entity<SelectState<Vec<&'static str>>>,
}
impl SequenceEditor {
    pub(in crate::gui::views::app_view) fn new(response: Option<&HttpResponseConfig>, window: &mut Window, cx: &mut Context<RustmanAppView>) -> Self {
        let rows=response.map(|r| r.sequence.iter().map(|s| Self::row(s,window,cx)).collect()).unwrap_or_default();
        let exhaustion=cx.new(|cx|SelectState::new(vec!["Hold last", "Stop matching"],Some(IndexPath::new(usize::from(response.is_some_and(|r|r.exhaustion==HttpSequenceExhaustion::StopMatching)))),window,cx));
        Self{rows,exhaustion}
    }
    fn row(value: &HttpSequenceStep, window: &mut Window, cx: &mut Context<RustmanAppView>) -> SequenceRow {
        SequenceRow{
            status:cx.new(|cx|InputState::new(window,cx).default_value(value.status.to_string())),
            delay:cx.new(|cx|InputState::new(window,cx).default_value(value.delay_ms.to_string())),
            body:cx.new(|cx|EditorState::new(window,cx).default_value(value.body.clone())),
        }
    }
    pub(in crate::gui::views::app_view) fn current(&self,cx:&App)->Result<(Vec<HttpSequenceStep>,HttpSequenceExhaustion),String>{
        let rows=self.rows.iter().enumerate().map(|(i,row)|Ok(HttpSequenceStep{
            status:row.status.read(cx).value().parse().map_err(|_|format!("Reply {} needs an HTTP status",i+1))?,
            delay_ms:row.delay.read(cx).value().parse().map_err(|_|format!("Reply {} needs a delay in milliseconds",i+1))?,
            body:row.body.read(cx).value().to_string(),
        })).collect::<Result<Vec<_>,String>>()?;
        validate_http_sequence(&rows).map_err(|e|e.user_message())?;
        let mode=if self.exhaustion.read(cx).selected_value()==Some(&"Stop matching") {HttpSequenceExhaustion::StopMatching}else{HttpSequenceExhaustion::HoldLast};
        Ok((rows,mode))
    }
}
impl RustmanAppView {
    pub(super) fn render_http_sequence(&self,disabled:bool,cx:&Context<Self>)->impl IntoElement {
        let sequence=&self.local_services.http_sequence;
        v_flex().w_full().min_w_0().gap_2()
            .child(Label::new("Optional: ordered status/body/delay replies, sharing the response headers. Empty uses the fixed response. Each request consumes its position before delay; no cycling or client retry. Reset clears hit/cursor state; in-flight replies keep their admitted value. Cursor events appear in the service log.").text_xs().whitespace_normal())
            .child(h_flex().gap_2().items_center()
                .child(Label::new(tr("After last reply")).text_xs())
                .child(Select::new(&sequence.exhaustion).w(px(170.)).disabled(disabled))
                .child(Button::new("http-sequence-add").small().label(tr("Add reply")).disabled(disabled || sequence.rows.len()>=16)
                    .on_click(cx.listener(|this,_,window,cx|{
                        let row=SequenceEditor::row(&HttpSequenceStep{status:200,body:String::new(),delay_ms:0},window,cx);
                        this.local_services.http_sequence.rows.push(row);cx.notify();
                    }))))
            // Keep the viewport bounded without capping the scroll content itself.
            .child(v_flex().id("http-sequence-rows")
                .h(px((sequence.rows.len() as f32 * 104.).min(240.)))
                .flex_shrink_0().overflow_y_scrollbar().gap_2()
                .children(sequence.rows.iter().enumerate().map(|(index,row)| {
                    h_flex().id(("http-sequence-row", index)).gap_2().min_w_0().flex_shrink_0().items_start()
                        .child(Label::new(format!("{}",index+1)).text_xs())
                        .child(v_flex().w(px(80.)).gap_1().child(Label::new(tr("Status")).text_xs()).child(Input::new(&row.status).w_full().disabled(disabled)))
                        .child(v_flex().w(px(90.)).gap_1().child(Label::new(tr("Delay ms")).text_xs()).child(Input::new(&row.delay).w_full().disabled(disabled)))
                        .child(v_flex().flex_1().min_w_0().gap_1().child(Label::new(tr("Body")).text_xs()).child(Editor::new(&row.body).w_full().h(px(70.)).disabled(disabled)))
                        .child(Button::new(("http-reply-up",index)).small().icon(IconName::ChevronUp).accessibility_label(tr("Move reply up")).tooltip(tr("Move reply up")).disabled(disabled || index==0)
                            .on_click(cx.listener(move|this,_,_,cx|{this.local_services.http_sequence.rows.swap(index,index-1);cx.notify();})))
                        .child(Button::new(("http-reply-remove",index)).small().icon(IconName::Delete).accessibility_label(tr("Remove reply")).tooltip(tr("Remove reply")).disabled(disabled)
                            .on_click(cx.listener(move|this,_,_,cx|{this.local_services.http_sequence.rows.remove(index);cx.notify();})))
                })))
    }
}
