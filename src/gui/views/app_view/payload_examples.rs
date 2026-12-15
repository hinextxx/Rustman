use super::*;
use gpui_kit::component::{Disableable, WindowExt, input::Input, list::ListItem};
use rustman_application::{
    domain::{RequestId, WorkspaceId},
    payload_examples::{PayloadExample, PayloadExamples, OperationPayload},
};

mod selection;
use selection::{ExamplesData, ExampleChoice};

pub(super) struct ExamplesState {
    module: AppModule,
    captured: Option<ExampleChoice>,
    operation: uuid::Uuid,
    workspace: (WorkspaceId, std::path::PathBuf),
    request: RequestId,
    name: Entity<InputState>,
    data: Option<ExamplesData>,
    busy: bool,
    error: Option<String>,
    confirm_load: Option<(usize, ExampleChoice)>,
    confirm_remove: Option<usize>,
}
impl RustmanAppView {
    pub(super) fn open_payload_examples(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_payload_examples_with_capture(None, window, cx);
    }
    pub(super) fn open_payload_examples_with_capture(&mut self, captured: Option<OperationPayload>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(workspace) = self.workspaces.identity() else {
            return;
        };
        let Some(request) = self.example_request_id(cx) else {
            self.set_local_error_message("Save this request before managing examples", cx);
            return;
        };
        let name = cx.new(|cx| {
            InputState::new(window, cx)
                .localized_placeholder("Example name (up to 64 bytes)", window, cx)
                .validate(|s, _| s.len() <= 64)
        });
        let state = cx.new(|_| ExamplesState {
            module: self.active_module,
            captured: captured.map(ExampleChoice::Operation),
            operation: uuid::Uuid::new_v4(),
            workspace,
            request,
            name,
            data: None,
            busy: false,
            error: None,
            confirm_load: None,
            confirm_remove: None,
        });
        self.payload_examples = Some(state.downgrade());
        self.request_payload_examples(&state, None, cx);
        let owner = cx.entity();
        self.open_deferred_dialog(cx, move |dialog, window, cx| {
            let layout = ui_layout::DialogLayout::new(window.viewport_size(), px(800.));
            let data = state.read(cx);
            let mut body = layout.content().gap_2()
                .child("Manual request content or explicitly captured payload only: 16 examples, 16 KiB each, 128 KiB total. No endpoint, authentication or session data is copied. Content may contain secrets; review before storing. REST files/multipart are excluded. gRPC examples belong to their original method.")
                .child(Input::new(&data.name))
                .child(h_flex().gap_2()
                    .child(Button::new("payload-example-capture").label(if data.captured.is_some() { "Store frozen payload as example" } else { "Store current content as example" }).disabled(data.busy || data.data.is_none()).on_click({
                        let owner = owner.clone(); let state = state.clone();
                        move |_, _, cx| { owner.update(cx, |this, cx| this.store_payload_example(&state, cx)); }
                    }))
                    .child(Button::new("payload-examples-refresh").label(tr("Reload examples")).disabled(data.busy).on_click({
                        let owner = owner.clone(); let state = state.clone();
                        move |_, _, cx| { owner.update(cx, |this, cx| this.request_payload_examples(&state, None, cx)); }
                    })))
                .child("Store changes examples only, not the saved request. Load replaces only the request-content draft; Send and Save remain explicit. Workspace backups include examples; collection export and duplication do not.");
            if data.busy { body = body.child(tr("Waiting for storage...")); }
            if let Some(error) = &data.error { body = body.child(error.clone()); }
            if let Some(examples) = &data.data {
                if examples.entries().is_empty() { body = body.child(tr("No payload examples saved for this request.")); }
                for (index, example) in examples.entries().iter().enumerate() {
                    let loading = data.confirm_load.as_ref().is_some_and(|(i, _)| *i == index);
                    let removing = data.confirm_remove == Some(index);
                    body = body.child(ListItem::new(("payload-example", index)).child(h_flex().gap_2()
                        .child(div().flex_1().min_w_0().child(example.0.clone()))
                        .child(Button::new(("example-load", index)).label(if loading { "Confirm replace content" } else { "Load into draft" }).disabled(data.busy).on_click({
                            let owner = owner.clone(); let state = state.clone();
                            move |_, window, cx| { owner.update(cx, |this, cx| this.load_payload_example(&state, index, window, cx)); }
                        }))
                        .child(Button::new(("example-remove", index)).label(if removing { tr("Confirm remove") } else { tr("Remove") }).disabled(data.busy).on_click({
                            let owner = owner.clone(); let state = state.clone();
                            move |_, _, cx| { owner.update(cx, |this, cx| this.remove_payload_example(&state, index, cx)); }
                        }))));
                }
            }
            layout.frame(dialog).title(tr("Payload examples")).child(layout.scrolling_form(px(420.)).child(body))
        });
    }
    fn examples_current(&mut self, state: &Entity<ExamplesState>, cx: &mut Context<Self>) -> bool {
        let state = state.read(cx);
        if self.workspaces.identity().as_ref() != Some(&state.workspace)
            || self.example_request_id(cx) != Some(state.request)
            || self.active_module != state.module
            || self.workspaces.frozen
            || self.shutdown_pending
        {
            self.set_local_error_message("The editor changed; reopen payload examples", cx);
            return false;
        }
        true
    }
    fn request_payload_examples(
        &mut self,
        state: &Entity<ExamplesState>,
        replacement: Option<ExamplesData>,
        cx: &mut Context<Self>,
    ) {
        if !self.examples_current(state, cx) {
            return;
        }
        let data = state.read(cx);
        if data.busy {
            return;
        }
        let operation = uuid::Uuid::new_v4();
        let intent = if data.module == AppModule::Rest {
            GuiIntent::PayloadExamples { operation, workspace: data.workspace.0, request: data.request,
                replacement: match replacement { Some(ExamplesData::Rest(data)) => Some(data), None => None, _ => return } }
        } else {
            GuiIntent::OperationExamples { operation, workspace: data.workspace.0, request: data.request,
                replacement: match replacement { Some(ExamplesData::Operation(data)) => Some(data), None => None, _ => return } }
        };
        let queued = self.queue_gui_intent(intent, cx);
        if queued {
            state.update(cx, |state, cx| {
                state.operation = operation;
                state.busy = true;
                state.error = None;
                state.confirm_load = None;
                state.confirm_remove = None;
                cx.notify();
            });
        }
    }
    fn store_payload_example(&mut self, state: &Entity<ExamplesState>, cx: &mut Context<Self>) {
        if !self.examples_current(state, cx) {
            return;
        }
        let data = state.read(cx);
        let Some(mut replacement) = data.data.clone() else {
            return;
        };
        if data.busy {
            return;
        }
        let result = data.captured.clone().map(Ok).unwrap_or_else(|| self.current_example_body(cx)).and_then(|body| replacement.push(data.name.read(cx).value().trim().into(), body));
        if let Err(error) = result { self.set_local_error_message(error, cx); return; }
        self.request_payload_examples(state, Some(replacement), cx);
    }
    fn remove_payload_example(
        &mut self,
        state: &Entity<ExamplesState>,
        index: usize,
        cx: &mut Context<Self>,
    ) {
        if !self.examples_current(state, cx) {
            return;
        }
        let data = state.read(cx);
        let Some(mut replacement) = data.data.clone() else {
            return;
        };
        if data.busy || index >= replacement.entries().len() {
            return;
        }
        if data.confirm_remove != Some(index) {
            state.update(cx, |state, cx| {
                state.confirm_remove = Some(index);
                state.confirm_load = None;
                cx.notify();
            });
            return;
        }
        replacement.remove(index);
        self.request_payload_examples(state, Some(replacement), cx);
    }
    fn load_payload_example(
        &mut self,
        state: &Entity<ExamplesState>,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.examples_current(state, cx) {
            return;
        }
        let current = match self.current_example_body(cx) { Ok(value) => value, Err(error) => { self.set_local_error_message(error, cx); return; } };
        let data = state.read(cx);
        if data.busy {
            return;
        }
        let Some(example) = data
            .data
            .as_ref()
            .and_then(|d| d.entries().get(index).cloned())
        else {
            return;
        };
        if data.confirm_load.as_ref() != Some(&(index, current.clone())) {
            state.update(cx, |state, cx| {
                state.confirm_load = Some((index, current));
                state.confirm_remove = None;
                cx.notify();
            });
            return;
        }
        if let ExampleChoice::Operation(payload) = &example.1 {
            match self.load_operation_example(payload, window, cx) {
                Ok(()) => { window.close_dialog(cx); self.set_local_toast_message("Loaded content into draft only. Save and Run remain explicit.", cx); }
                Err(error) => self.set_local_error_message(error, cx),
            }
            return;
        }
        let ExampleChoice::Rest(body) = example.1 else { unreachable!() };
        if !self.queue_gui_intent(
            GuiIntent::SetRequestBody {
                request_id: self.rest.active_request_id.clone(),
                body: body.clone(),
            },
            cx,
        ) {
            return;
        }
        let body = view_state::ViewBody::from(&body);
        self.rest.is_hydrating_editor = true;
        self.rest.body_input.update(cx, |input, cx| {
            input.set_value(
                body.text_value().unwrap_or_default().to_string(),
                window,
                cx,
            )
        });
        self.rest.body_type_select.update(cx, |input, cx| {
            input.set_selected_value(&body.kind_label(), window, cx)
        });
        let rows = snapshot_sync::build_key_value_editor_rows(
            body.form_rows().unwrap_or_default(),
            window,
            cx,
        );
        self.apply_key_value_editors(
            rest_actions::KeyValueEditorUpdate {
                params_rows: None,
                headers_rows: None,
                body_form_rows: Some(rows),
                variables_rows: None,
                websocket_protocol_rows: None,
                request_id: self.rest.active_request_id.clone(),
            },
            cx,
        );
        self.rest.request_pane_tab = RequestPaneTab::Body;
        let owner = cx.entity();
        cx.defer(move |cx| owner.update(cx, |view, _| view.rest.is_hydrating_editor = false));
        window.close_dialog(cx);
        self.set_local_toast_message(
            "Loaded body into draft only. Review, then Send or Save explicitly.",
            cx,
        );
    }
    pub(super) fn apply_payload_examples(
        &mut self,
        operation: uuid::Uuid,
        result: Result<PayloadExamples, String>,
        cx: &mut Context<Self>,
    ) {
        self.apply_examples_data(operation, result.map(ExamplesData::Rest), cx);
    }
    pub(super) fn apply_operation_examples(&mut self, operation: uuid::Uuid, result: Result<PayloadExamples<OperationPayload>, String>, cx: &mut Context<Self>) {
        self.apply_examples_data(operation, result.map(ExamplesData::Operation), cx);
    }
    fn apply_examples_data(&mut self, operation: uuid::Uuid, result: Result<ExamplesData, String>, cx: &mut Context<Self>) {
        let Some(state) = self.payload_examples.as_ref().and_then(WeakEntity::upgrade) else {
            return;
        };
        if state.read(cx).operation != operation
            || self.workspaces.identity().as_ref() != Some(&state.read(cx).workspace)
        {
            return;
        }
        state.update(cx, |state, cx| {
            state.busy = false;
            match result {
                Ok(data) => {
                    state.data = Some(data);
                    state.error = None;
                }
                Err(error) => state.error = Some(error),
            }
            cx.notify();
        });
        cx.notify();
    }
}
