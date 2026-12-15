use gpui_kit::component::input::Editor;
use gpui_kit::component::label::Label;
use super::*;
impl Render for GrpcWorkspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.hydrate(window, cx);
        let can_send = self.control.as_ref().is_some_and(GrpcControl::can_send);
        let selected_method = self
            .method
            .read(cx)
            .selected_value()
            .and_then(|path| self.schema.methods.iter().find(|m| &m.path == path));
        let kind = selected_method.map_or("No method selected", |m| m.label());
        let client_streaming = selected_method.is_some_and(|m| m.client_streaming);
        let (copy_label, copy_empty) = match self.response_tab {
            1 => ("Copy headers", self.headers.is_empty()),
            2 => ("Copy trailers", self.trailers.is_empty()),
            _ => ("Copy messages", self.messages.is_empty()),
        };
        let editor = match self.tab {
            1 => div()
                .flex_1()
                .min_h_0()
                .child(Editor::new(&self.metadata).h_full())
                .into_any_element(),
            2 => TextView::markdown(grpc_text_view_id("schema", self.details_revision), self.details.clone())
                .scrollable(true).selectable(true).size_full().flex_1().min_h_0().into_any_element(),
            _ => div()
                .flex_1()
                .min_h_0()
                .child(Editor::new(&self.message).h_full())
                .into_any_element(),
        };
        let response = if self.response_tab == 0 {
            if self.messages.is_empty() {
                centered_content(
                    "grpc-empty",
                    super::super::ui_layout::empty_state_content(cx,
                        if self.busy && self.schema_lifecycle.is_loading() {
                            "Loading schema"
                        } else if self.busy { "Waiting for response messages" } else { "No response messages" },
                        if self.busy && self.schema_lifecycle.is_loading() {
                            "Schema loading does not call the selected method. Cancel stops loading."
                        } else if self.busy {
                            "The call is active. Cancel stops the whole call; no message is replayed."
                        } else if selected_method.is_some() {
                            "Review the call status above. Use Call to explicitly try the selected method."
                        } else {
                            "Choose a method and call the service."
                        }),
                )
                .into_any_element()
            } else {
                TextView::markdown(grpc_text_view_id("body", self.preview_revision), self.preview.clone())
                    .scrollable(true).selectable(true).size_full().flex_1().min_h_0().into_any_element()
            }
        } else {
            let rows = if self.response_tab == 1 {
                &self.headers
            } else {
                &self.trailers
            };
            if rows.is_empty() {
                centered_content(
                    "grpc-metadata-empty",
                    super::super::ui_layout::empty_state_content(cx,
                        "No metadata received", "Headers and trailers appear after calling a service."),
                )
                .into_any_element()
            } else {
                let content = rows
                    .iter()
                    .map(|(k, v)| format!("{k}: {v}"))
                    .collect::<Vec<_>>()
                    .join("\n");
                TextView::markdown(
                        grpc_text_view_id(if self.response_tab == 1 {"headers"} else {"trailers"}, self.generation),
                        super::super::markdown_code_block("text", &content))
                    .scrollable(true).selectable(true).size_full().flex_1().min_h_0()
                .into_any_element()
            }
        };
        v_flex().size_full().min_w_0().min_h_0().gap_2().p(PANEL_PADDING)
            .child(h_flex().w_full().items_center().gap_2().flex_shrink_0()
                .child(div().flex_1().min_w_0().child(Input::new(&self.name)))
                .child(Button::new("grpc-new").icon(IconName::Plus).label(tr("New")).disabled(self.busy).on_click(cx.listener(|this,_,_,cx|this.new_request(cx))))
                .child(Button::new("grpc-save").icon(IconName::File).label(tr("Save")).disabled(self.busy || self.awaiting_created.is_some()).on_click(cx.listener(|this,_,_,cx|this.save(cx))))
                .child(Button::new("grpc-examples").label(tr("Examples")).disabled(self.busy || self.id.is_none()).on_click(cx.listener(|_,_,_,cx|cx.emit(WorkspaceEvent::Examples))))
                .child(Button::new("grpc-security").icon(IconName::Settings).label(tr("Security")).disabled(self.busy).on_click(cx.listener(|this,_,_,cx|cx.emit(WorkspaceEvent::Security(this.id.clone()))))))
            .child(h_flex().w_full().items_center().gap_2().flex_shrink_0().flex_wrap()
                .child(div().flex_1().flex_basis(px(240.)).min_w(px(240.)).child(Input::new(&self.endpoint).cleanable(true).disabled(self.busy)))
                .child(Button::new("grpc-endpoint-variables").ghost().label("{ }")
                    .accessibility_label(tr("Endpoint variables"))
                    .tooltip(tr("Insert variable names without discovery or execution"))
                    .disabled(!self.endpoint_editable())
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(WorkspaceEvent::EndpointVariables))))
                .child(Button::new("grpc-import").label(tr("Import .proto")).disabled(self.busy).on_click(cx.listener(|this,_,_,cx|this.import_proto(cx))))
                .child(form_action("grpc-discover").label(if self.schema.methods.is_empty(){tr("Discover")}else{tr("Refresh schema")}).disabled(self.busy).on_click(cx.listener(|this,_,_,cx|this.discover(cx)))))
            .child(div().text_xs().flex_shrink_0().text_color(cx.theme().muted_foreground).child(self.schema_lifecycle.label()))
            .child(h_flex().w_full().items_center().gap_2().flex_shrink_0().flex_wrap()
                .child(div().flex_1().flex_basis(px(240.)).min_w(px(240.)).child(Select::new(&self.method).placeholder(tr("Search service / method")).w_full().disabled(self.busy)))
                .child(div().text_sm().child(tr("Deadline (ms)")))
                .child(div().w(px(105.)).child(Input::new(&self.timeout).disabled(self.busy)))
                .child(form_action("grpc-call").primary().label(if self.busy{tr("Cancel")}else{tr("Call")}).on_click(cx.listener(|this,_,_,cx|this.call(cx)))))
            .child(v_flex().flex_1().flex_basis(px(0.)).min_h_0().overflow_hidden()
                .child(super::super::ui_layout::workspace_tabs("grpc-input-tabs").selected_index(self.tab).child(Tab::new().label(tr("Message"))).child(Tab::new().label(tr("Metadata"))).child(Tab::new().label(tr("Schema"))).on_click(cx.listener(|this,ix,_,cx|{this.tab = *ix;cx.notify();})))
                .child(h_flex().w_full().min_w_0().flex_shrink_0().items_center().flex_wrap().gap_2().px_2().py_1()
                    .child(div().flex_grow(1.).text_sm().text_color(cx.theme().muted_foreground).child(tr(kind)))
                        .child(Button::new("grpc-check-message").small().label(tr("Validate")).disabled(self.busy || self.method.read(cx).selected_value().is_none())
                            .accessibility_label(tr("Check literal message against loaded descriptors without Call")).tooltip(tr("Check literal message against loaded descriptors without Call"))
                            .on_click(cx.listener(|this, _, _, cx| this.validate_draft_message(cx))))
                        .child(Button::new("grpc-message-guide").small().label(tr("Field guide...")).disabled(self.method.read(cx).selected_value().is_none())
                            .on_click(cx.listener(|this, _, window, cx| this.show_message_guidance(window, cx))))
                        .child(Button::new("grpc-add-field").small().label(tr("Insert field...")).disabled(self.busy || self.method.read(cx).selected_value().is_none())
                            .on_click(cx.listener(|this, _, window, cx| this.insert_template_field(window, cx))))
                        .child(Button::new("grpc-template").small().label(tr("Generate template"))
                            .accessibility_label(tr("Fill an empty message from the selected schema. Clear existing input first; switching methods never replaces it.")).tooltip(tr("Fill an empty message from the selected schema. Clear existing input first; switching methods never replaces it."))
                            .disabled(self.busy || !self.message.read(cx).value().trim().is_empty() || self.method.read(cx).selected_value().is_none())
                            .on_click(cx.listener(|this,_,window,cx| this.generate_template(window,cx))))
                    .when(client_streaming, |toolbar| toolbar
                        .child(Button::new("grpc-stream-send").small().label(tr("Send message")).disabled(!can_send).on_click(cx.listener(|this,_,_,cx|this.send_message(cx))))
                        .child(Button::new("grpc-half-close").small().label(tr("Finish sending")).accessibility_label(tr("Half-close the request stream after queued messages; responses continue. Cancel stops the entire call.")).tooltip(tr("Half-close the request stream after queued messages; responses continue. Cancel stops the entire call.")).disabled(!can_send).on_click(cx.listener(|this,_,_,cx|{if let Some(control)=&mut this.control{control.finish_sending();this.status="Local send stream closed; queued messages may still be in transit. Waiting for response.".into();}cx.notify();})))))
                .child(editor))
            .child(v_flex().flex_1().flex_basis(px(0.)).min_h_0().overflow_hidden()
                .child(super::super::ui_layout::status_strip(cx).id("grpc-status").overflow_hidden().tooltip({let status=tr(&self.status).to_owned(); move |window,cx|gpui_kit::component::tooltip::Tooltip::new(status.clone()).build(window,cx)}).child(Label::new(tr(&self.status).to_owned()).w_full().whitespace_normal()))
                .child(super::super::ui_layout::workspace_tabs("grpc-response-tabs").selected_index(self.response_tab).child(Tab::new().label(tr("Messages"))).child(Tab::new().label(tr("Headers"))).child(Tab::new().label(tr("Trailers"))).on_click(cx.listener(|this,ix,_,cx|{this.response_tab = *ix;cx.notify();})))
                .child(h_flex().w_full().min_w_0().items_center().justify_between().flex_wrap().gap_2().flex_shrink_0().px_2().py_1()
                    .child(div().text_xs().text_color(cx.theme().muted_foreground).child(format!("{}: 32 KiB | {}", tr("Preview"), tr("{retained} retained / {received} received")
                        .replace("{retained}", &self.messages.len().to_string())
                        .replace("{received}", &self.total_messages.to_string()))))
                    .child(h_flex().items_center().gap_2()
                        .child(Button::new("grpc-prev").small().icon(IconName::ChevronLeft).accessibility_label(tr("Previous retained message")).tooltip(tr("Previous retained message")).disabled(self.messages.is_empty() || self.message_index==0).on_click(cx.listener(|this,_,_,cx|{this.message_index=this.message_index.saturating_sub(1);this.refresh_preview();cx.notify();})))
                        .child(div().text_sm().child(if self.messages.is_empty(){"0 / 0".into()}else{format!("{} / {}",self.message_index+1,self.messages.len())}))
                        .child(Button::new("grpc-next").small().icon(IconName::ChevronRight).accessibility_label(tr("Next retained message")).tooltip(tr("Next retained message")).disabled(self.messages.is_empty() || self.message_index+1>=self.messages.len()).on_click(cx.listener(|this,_,_,cx|{this.message_index=(this.message_index+1).min(this.messages.len().saturating_sub(1));this.refresh_preview();cx.notify();}))))
                    .child(Button::new("grpc-copy").small().icon(IconName::Copy).label(tr(copy_label)).disabled(copy_empty)
                        .tooltip(tr("Copy full retained content from the selected response tab; values may be private"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            let (content, notice) = match this.response_tab {
                                1 | 2 => {
                                    let rows = if this.response_tab == 1 { &this.headers } else { &this.trailers };
                                    (rows.iter().map(|(key, value)| format!("{key}: {value}")).collect::<Vec<_>>().join("\n"),
                                        if this.response_tab == 1 { "Retained headers copied" } else { "Retained trailers copied" })
                                }
                                _ => (format!("[{}]", this.messages.iter().cloned().collect::<Vec<_>>().join(",\n")), "Retained messages copied (untruncated)"),
                            };
                            cx.write_to_clipboard(ClipboardItem::new_string(content));
                            cx.emit(WorkspaceEvent::Copied(notice));
                        }))))
                .child(response))
    }
}

// TextView's debounced parser needs a fresh key for an immediately selected message.
fn grpc_text_view_id(channel: &str, revision: u64) -> gpui_kit::ElementId {
    gpui_kit::ElementId::Name(format!("grpc-{channel}-{revision}").into())
}
