use super::*;

impl Iec104WorkspaceView {
    fn control_preview(&mut self, cx: &mut Context<Self>) {
        let ioa = self.text("ioa", cx);
        let value = self.text("control_value", cx);
        let kind = self
            .control_kind
            .read(cx)
            .selected_value()
            .copied()
            .unwrap_or("Single");
        match parse_control(kind, &ioa, &value) {
            Ok(control) => {
                self.preview = Some(control);
                self.validation = None;
            }
            Err(error) => {
                self.validation = Some(error);
            }
        }
        cx.notify();
    }

    pub(super) fn render_controls(&self, cx: &Context<Self>) -> impl IntoElement {
        let disabled = !self.activity.connected()
            || !self.snapshot.controls_enabled
            || self.activity.action_pending();
        v_flex().size_full().gap_3().p_3().overflow_y_scrollbar()
            .child("Direct controls only. Enable controls before connecting. No select-before-operate, clock synchronization, reset or automatic replay.")
            .child("The local RTU sends confirmation without termination. Rustman reports completion as unverified and closes that session at the deadline to prevent a late reply from matching another command.")
            .child(h_flex().gap_2().items_end().flex_wrap()
                .child(v_flex().w(px(180.)).gap_1().child(tr("Command type")).child(Select::new(&self.control_kind).w_full().disabled(disabled || self.preview.is_some())))
                .child(v_flex().w(px(140.)).gap_1().child(tr("Target IOA")).child(Input::new(&self.fields["ioa"]).disabled(disabled || self.preview.is_some())))
                .child(v_flex().w(px(210.)).gap_1().child(tr("Value: bool / 1,2 / float")).child(Input::new(&self.fields["control_value"]).disabled(disabled || self.preview.is_some())))
                .child(Button::new("iec104-preview").with_size(FORM_CONTROL_SIZE).label(tr("Preview control")).disabled(disabled || self.preview.is_some())
                    .on_click(cx.listener(|this,_,_,cx|this.control_preview(cx)))))
            .when_some(self.validation.clone(), |this,error|this.child(div().text_color(cx.theme().danger).child(error)))
            .when_some(self.preview.clone(), |this,preview|this.child(v_flex().gap_2().p_3().border_1().border_color(cx.theme().border).rounded(cx.theme().radius)
                .child(format!("Target {}:{} / CA {} / {:?}", self.draft.host,self.draft.port,self.draft.common_address,preview))
                .child("This changes a remote process point. Confirmation is not proof of the physical outcome; verify the value by reading it back.")
                .child(h_flex().gap_2()
                    .child(Button::new("iec104-confirm").with_size(FORM_CONTROL_SIZE).primary().label(tr("Confirm and send")).disabled(disabled)
                        .on_click(cx.listener(|this,_,_,cx| {
                            if let Some(command) = this.preview.take() { this.execute(Iec104Command::Control(command), cx); }
                        })))
                    .child(Button::new("iec104-cancel-preview").with_size(FORM_CONTROL_SIZE).label(tr("Cancel"))
                        .on_click(cx.listener(|this,_,_,cx| {this.preview = None; cx.notify();}))))))
    }
}

fn parse_control(kind: &str, ioa: &str, value: &str) -> Result<Iec104Control, String> {
    let ioa = ioa
        .parse::<u32>()
        .map_err(|_| "IOA must be an unsigned integer")?;
    let control = match kind {
        "Single" => Iec104Control::Single {
            ioa,
            value: value
                .parse()
                .map_err(|_| "Single value must be true or false")?,
        },
        "Double" => Iec104Control::Double {
            ioa,
            value: value.parse().map_err(|_| "Double value must be 1 or 2")?,
        },
        "Float setpoint" => Iec104Control::FloatSetpoint {
            ioa,
            value: value
                .parse()
                .map_err(|_| "Setpoint must be a finite float32")?,
        },
        _ => return Err("Unsupported control kind".into()),
    };
    control.validate()?;
    Ok(control)
}
